use std::ops::ControlFlow::{Break, Continue};

use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult};
use serde::Deserialize;

use super::{
    ImmediateTool, ToolContext, display_path, error, parse_arguments, resolve, source_text,
    tools::{MAX_OUTPUT, success},
};

#[derive(Debug)]
pub struct ReadTool {
    descriptor: ToolDescriptor,
}

impl ReadTool {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "read",
                "Read a bounded range from one workspace text file",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "path": {"type": "string", "description": "Workspace-relative file path"},
                        "offset": {"type": "integer", "minimum": 1},
                        "limit": {"type": "integer", "minimum": 1, "maximum": 200}
                    },
                    "required": ["path"]
                }),
            )
            .with_prompt(
                "Read workspace files",
                vec!["Use read to examine a file before editing it".to_string()],
            ),
        }
    }
}

impl Default for ReadTool {
    fn default() -> Self {
        Self::new()
    }
}

impl ImmediateTool for ReadTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn execute(&self, call: &ToolCall, context: &ToolContext) -> ToolResult {
        self.read(call, context)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArguments {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

impl ReadTool {
    fn read(&self, call: &ToolCall, context: &ToolContext) -> ToolResult {
        self.read_result(call, context)
            .unwrap_or_else(|result| result)
    }

    fn read_result(
        &self,
        call: &ToolCall,
        context: &ToolContext,
    ) -> Result<ToolResult, ToolResult> {
        let arguments: ReadArguments = parse_arguments(call, "read")?;
        let offset = arguments.offset.unwrap_or(1);
        let limit = arguments.limit.unwrap_or(100);
        (offset > 0 && (1..=200).contains(&limit))
            .then_some(())
            .ok_or_else(|| {
                error(
                    call,
                    "read offset must be at least 1 and limit must be between 1 and 200"
                        .to_string(),
                )
            })?;
        let path =
            resolve(&context.root, &arguments.path).map_err(|message| error(call, message))?;
        let source = source_text(&path, context).map_err(|message| error(call, message))?;
        let metadata = source.buffer.map(|snapshot| {
            format!(
                "buffer:{} revision:{} path:{}\n",
                snapshot.buffer_id,
                snapshot.revision,
                display_path(&context.root, &path)
            )
        });
        let output = metadata
            .into_iter()
            .chain(
                source
                    .text
                    .lines()
                    .enumerate()
                    .skip(offset - 1)
                    .take(limit)
                    .map(|(index, line)| format!("{}:{}\n", index + 1, line)),
            )
            .try_fold(String::new(), |content, row| {
                match content.len() + row.len() <= MAX_OUTPUT {
                    true => Continue(content + row.as_str()),
                    false => Break(content),
                }
            });
        let (content, output_truncated) = match output {
            Continue(content) => (content, false),
            Break(content) => (content, true),
        };
        let range_truncated = (offset - 1).saturating_add(limit) < source.text.lines().count();
        Ok(success(call, content, output_truncated || range_truncated))
    }
}
