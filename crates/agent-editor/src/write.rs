use std::path::PathBuf;

use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult, ToolResultStatus};
use serde::Deserialize;

use super::{
    AgentBufferId, ToolContext,
    host::{AgentHost, WorkspaceTextReplacement},
    registry::{AgentTool, MainThreadTool, PreparedTool, ToolOutcome},
    tools,
};

#[derive(Debug)]
pub struct ExactReplacement {
    descriptor: ToolDescriptor,
}

impl ExactReplacement {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "edit",
                "Apply one exact-text replacement to a workspace text file. Read it first. To initialize an empty existing file, use old_text=\"\" and do not create another file. If read returns buffer metadata, supply both buffer_id and expected_revision; for a closed file, omit both. This must be the only tool call in its round.",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "buffer_id": {"type": "integer", "minimum": 1},
                        "path": {"type": "string", "description": "Workspace-relative file path"},
                        "expected_revision": {"type": "integer"},
                        "old_text": {"type": "string"},
                        "new_text": {"type": "string"}
                    },
                    "required": ["path", "old_text", "new_text"]
                }),
            )
            .exclusive()
            .with_prompt(
                "Edit existing files with exact replacements",
                vec![
                    "Use edit for targeted replacements in an existing file; never claim an edit without a successful result".to_string(),
                ],
            ),
        }
    }

    fn prepare_arguments(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        arguments: WriteArguments,
    ) -> Result<PreparedTool, ToolResult> {
        let (path, target) = self.validated_target(call, context, &arguments)?;
        let relative = tools::display_path(&context.root, &path);
        Ok(PreparedTool::MainThread(Box::new(
            PreparedExactReplacement {
                call: call.clone(),
                target,
                path,
                relative,
                old_text: arguments.old_text,
                new_text: arguments.new_text,
            },
        )))
    }

    fn validated_target(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        arguments: &WriteArguments,
    ) -> Result<(PathBuf, WriteTarget), ToolResult> {
        Self::validate_replacement(call, arguments)?;
        let target = arguments.target(call)?;
        let path = tools::resolve(&context.root, &arguments.path)
            .map_err(|message| tools::error(call, message))?;
        Self::validate_binding(call, context, &path, target)?;
        Self::validate_source(call, context, &path, &arguments.old_text)?;
        Ok((path, target))
    }

    fn validate_binding(
        call: &ToolCall,
        context: &ToolContext,
        path: &std::path::Path,
        target: WriteTarget,
    ) -> Result<(), ToolResult> {
        let WriteTarget::OpenBuffer {
            buffer_id,
            expected_revision,
        } = target
        else {
            return Ok(());
        };
        let valid = context.buffers.iter().any(|buffer| {
            buffer.path == path
                && buffer.buffer_id == buffer_id
                && buffer.revision == expected_revision
        });
        valid.then_some(()).ok_or_else(|| {
            tools::error(
                call,
                "write buffer ID, path, and revision must match the captured open buffer"
                    .to_string(),
            )
        })
    }

    fn validate_source(
        call: &ToolCall,
        context: &ToolContext,
        path: &std::path::Path,
        old_text: &str,
    ) -> Result<(), ToolResult> {
        let source =
            tools::source_text(path, context).map_err(|message| tools::error(call, message))?;
        if Self::valid_old_text(source.text(), old_text) {
            return Ok(());
        }
        Err(tools::error(
            call,
            "write requires exactly one old-text match; empty old_text is allowed only for an empty file".to_string(),
        ))
    }

    fn validate_replacement(call: &ToolCall, arguments: &WriteArguments) -> Result<(), ToolResult> {
        (arguments.old_text != arguments.new_text)
            .then_some(())
            .ok_or_else(|| {
                tools::error(call, "write old_text must differ from new_text".to_string())
            })
    }

    fn valid_old_text(text: &str, old_text: &str) -> bool {
        if old_text.is_empty() {
            text.is_empty()
        } else {
            text.match_indices(old_text).take(2).count() == 1
        }
    }
}

impl Default for ExactReplacement {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentTool for ExactReplacement {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        let arguments: WriteArguments = tools::parse_arguments(call, "edit")?;
        self.prepare_arguments(call, context, arguments)
    }
}

#[derive(Debug, Clone, Copy)]
enum WriteTarget {
    OpenBuffer {
        buffer_id: AgentBufferId,
        expected_revision: i32,
    },
    WorkspaceFile,
}

#[derive(Debug)]
pub struct FullFileWrite {
    descriptor: ToolDescriptor,
    replacement: ExactReplacement,
}

impl FullFileWrite {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "write",
                "Replace the complete contents of one existing workspace text file. Read it first and use edit for targeted changes. If read returns buffer metadata, supply both buffer_id and expected_revision; for a closed file, omit both. This must be the only tool call in its round.",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "buffer_id": {"type": "integer", "minimum": 1},
                        "path": {"type": "string", "description": "Workspace-relative file path"},
                        "expected_revision": {"type": "integer"},
                        "content": {"type": "string", "description": "Complete replacement content"}
                    },
                    "required": ["path", "content"]
                }),
            )
            .exclusive()
            .with_prompt(
                "Replace the complete contents of an existing file",
                vec![
                    "Use write for a complete rewrite after reading the file; use edit for targeted changes".to_string(),
                ],
            ),
            replacement: ExactReplacement::new(),
        }
    }
}

impl Default for FullFileWrite {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentTool for FullFileWrite {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        let arguments: FullWriteArguments = tools::parse_arguments(call, "write")?;
        let arguments = arguments.into_replacement(call, context)?;
        self.replacement.prepare_arguments(call, context, arguments)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FullWriteArguments {
    buffer_id: Option<u64>,
    path: String,
    expected_revision: Option<i32>,
    content: String,
}

impl FullWriteArguments {
    fn into_replacement(
        self,
        call: &ToolCall,
        context: &ToolContext,
    ) -> Result<WriteArguments, ToolResult> {
        let path = tools::resolve(&context.root, &self.path)
            .map_err(|message| tools::error(call, message))?;
        let source =
            tools::source_text(&path, context).map_err(|message| tools::error(call, message))?;
        Ok(WriteArguments {
            buffer_id: self.buffer_id,
            path: self.path,
            expected_revision: self.expected_revision,
            old_text: source.text().to_owned(),
            new_text: self.content,
        })
    }
}

#[derive(Debug)]
struct PreparedExactReplacement {
    call: ToolCall,
    target: WriteTarget,
    path: PathBuf,
    relative: String,
    old_text: String,
    new_text: String,
}

impl PreparedExactReplacement {
    fn request(&self) -> WorkspaceTextReplacement {
        let request = WorkspaceTextReplacement::new(
            self.path.clone(),
            self.old_text.clone(),
            self.new_text.clone(),
        );
        match self.target {
            WriteTarget::OpenBuffer {
                buffer_id,
                expected_revision,
            } => request.with_buffer(buffer_id, expected_revision),
            WriteTarget::WorkspaceFile => request,
        }
    }

    fn execute_result(self, host: &mut dyn AgentHost) -> Result<ToolOutcome, ToolResult> {
        let change = host
            .replace_workspace_text(self.request())
            .map_err(|error| tools::error(&self.call, error.to_string()))?;
        let result = ToolResult {
            call_id: self.call.id,
            status: ToolResultStatus::Success,
            content: format!(
                "Applied exact replacement to {}; revision is now {}. Automatic save and language synchronization are handled separately; the file is not claimed to be saved.",
                self.relative, change.revision
            )
            .chars()
            .take(512)
            .collect(),
            truncated: false,
        };
        Ok(ToolOutcome::edited(result, change))
    }
}

impl MainThreadTool for PreparedExactReplacement {
    fn execute(self: Box<Self>, host: &mut dyn AgentHost) -> ToolOutcome {
        self.execute_result(host)
            .unwrap_or_else(ToolOutcome::immediate)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteArguments {
    buffer_id: Option<u64>,
    path: String,
    expected_revision: Option<i32>,
    old_text: String,
    new_text: String,
}

impl WriteArguments {
    fn target(&self, call: &ToolCall) -> Result<WriteTarget, ToolResult> {
        match (self.buffer_id, self.expected_revision) {
            (Some(buffer_id), Some(expected_revision)) => Ok(WriteTarget::OpenBuffer {
                buffer_id: AgentBufferId::from_raw(buffer_id),
                expected_revision,
            }),
            (None, None) => Ok(WriteTarget::WorkspaceFile),
            _ => Err(tools::error(
                call,
                "write buffer_id and expected_revision must be supplied together".to_string(),
            )),
        }
    }
}
