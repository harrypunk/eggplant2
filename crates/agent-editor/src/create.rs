use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult, ToolResultStatus};
use serde::Deserialize;

use super::{
    ToolContext,
    host::{AgentHost, CreateTextFile},
    registry::{AgentTool, MainThreadTool, PreparedTool, ToolOutcome},
    tools,
};
use app::workspace::CreateTarget;

#[derive(Debug)]
pub struct FileCreation {
    descriptor: ToolDescriptor,
}

impl FileCreation {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "create",
                "Create one new text file without overwriting an existing path. Read the workspace first. This must be the only tool call in its round.",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "path": {"type": "string", "description": "Workspace-relative path for the new file"},
                        "content": {"type": "string", "description": "Complete UTF-8 text content for the new file"}
                    },
                    "required": ["path", "content"]
                }),
            )
            .exclusive()
            .with_prompt(
                "Create new files without overwriting",
                vec!["Use create only when the target does not already exist".to_string()],
            ),
        }
    }

    fn target(
        &self,
        call: &ToolCall,
        root: &std::path::Path,
        path: &str,
    ) -> Result<CreateTarget, ToolResult> {
        let target = CreateTarget::parse(path).map_err(|error| tools::error(call, error))?;
        if target.is_directory() {
            return Err(tools::error(
                call,
                "create requires a file path, not a directory".to_string(),
            ));
        }
        let path = root.join(target.relative());
        match std::fs::symlink_metadata(&path) {
            Ok(_) => Err(tools::error(
                call,
                format!("create target already exists: {}", path.display()),
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(target),
            Err(error) => Err(tools::error(call, error.to_string())),
        }
    }
}

impl Default for FileCreation {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentTool for FileCreation {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        let arguments: CreateArguments = tools::parse_arguments(call, "create")?;
        let target = self.target(call, &context.root, &arguments.path)?;
        let relative = target.relative().to_path_buf();
        Ok(PreparedTool::MainThread(Box::new(PreparedFileCreation {
            call: call.clone(),
            relative: relative.clone(),
            request: CreateTextFile::new(context.root.clone(), relative, arguments.content),
        })))
    }
}

#[derive(Debug)]
struct PreparedFileCreation {
    call: ToolCall,
    relative: std::path::PathBuf,
    request: CreateTextFile,
}

impl PreparedFileCreation {
    fn execute_result(self, host: &mut dyn AgentHost) -> Result<ToolOutcome, ToolResult> {
        let change = host
            .create_text_file(self.request)
            .map_err(|error| tools::error(&self.call, error.to_string()))?;
        Ok(ToolOutcome::edited(
            ToolResult {
                call_id: self.call.id,
                status: ToolResultStatus::Success,
                content: format!(
                    "Created {}; revision is now {}. Automatic save and language synchronization are handled separately; the file is not claimed to be saved.",
                    self.relative.display(),
                    change.revision
                ),
                truncated: false,
            },
            change,
        ))
    }
}

impl MainThreadTool for PreparedFileCreation {
    fn execute(self: Box<Self>, host: &mut dyn AgentHost) -> ToolOutcome {
        self.execute_result(host)
            .unwrap_or_else(ToolOutcome::immediate)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateArguments {
    path: String,
    content: String,
}
