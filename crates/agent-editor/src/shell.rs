use std::{sync::Arc, time::Duration};

use app::process::{
    CommandError, CommandExecutor, CommandOutcome, CommandRequest, CommandResult,
    LocalCommandExecutor,
};
use eggplant_agent::{CancellationToken, ToolCall, ToolDescriptor, ToolResult, ToolResultStatus};
use serde::Deserialize;

use super::{PreparedTool, ToolContext, error};

const DEFAULT_TIMEOUT_SECONDS: u64 = 30;
const MAX_TIMEOUT_SECONDS: u64 = 120;

#[derive(Debug)]
pub struct ShellTool {
    descriptor: ToolDescriptor,
    executor: Arc<dyn CommandExecutor>,
}

impl ShellTool {
    pub fn new() -> Self {
        Self::with_executor(Arc::new(LocalCommandExecutor::default()))
    }

    pub fn with_executor(executor: Arc<dyn CommandExecutor>) -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "bash",
                "Run a bounded shell command in the workspace for build/test verification",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "command": {"type": "string"},
                        "timeout": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": MAX_TIMEOUT_SECONDS,
                            "description": "Optional timeout in seconds (default 30)"
                        }
                    },
                    "required": ["command"]
                }),
            )
            .exclusive()
            .with_prompt(
                "Run bounded local build/test commands",
                vec![
                    "Use bash to verify changes with actual build/test output. Commands run in the workspace with a finite timeout, no interactive stdin, a secret-safe environment, and bounded combined stdout/stderr. Nonzero exits and truncation remain visible."
                        .to_string(),
                ],
            ),
            executor,
        }
    }
}

impl Default for ShellTool {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellArguments {
    command: String,
    timeout: Option<u64>,
}

impl super::AgentTool for ShellTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        self.prepare_with_cancellation(call, context, CancellationToken::default())
    }

    fn prepare_with_cancellation(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        cancellation: CancellationToken,
    ) -> Result<PreparedTool, ToolResult> {
        let arguments: ShellArguments = super::parse_arguments(call, "bash")?;
        let seconds = arguments.timeout.unwrap_or(DEFAULT_TIMEOUT_SECONDS);
        if !(1..=MAX_TIMEOUT_SECONDS).contains(&seconds) {
            return Ok(PreparedTool::Immediate(error(
                call,
                format!("timeout must be between 1 and {MAX_TIMEOUT_SECONDS} seconds"),
            )));
        }
        let request = match CommandRequest::new(
            arguments.command,
            context.root.clone(),
            Duration::from_secs(seconds),
        ) {
            Ok(request) => request,
            Err(error) => return Ok(PreparedTool::Immediate(command_error(call, error))),
        };
        let result = match self.executor.execute(request, cancellation) {
            Ok(result) => result,
            Err(error) => return Ok(PreparedTool::Immediate(command_error(call, error))),
        };
        Ok(PreparedTool::Immediate(command_result(
            call, result, seconds,
        )))
    }
}

fn command_error(call: &ToolCall, error_value: CommandError) -> ToolResult {
    error(call, error_value.to_string())
}

fn command_result(call: &ToolCall, result: CommandResult, seconds: u64) -> ToolResult {
    let output = match result.output.is_empty() {
        true => "(no output)".to_string(),
        false => result.output,
    };
    let (status, content) = match result.outcome {
        CommandOutcome::Exit(0) => (ToolResultStatus::Success, output),
        CommandOutcome::Exit(code) => (
            ToolResultStatus::Error,
            format!("{output}\nCommand exited with code {code}"),
        ),
        CommandOutcome::TimedOut => (
            ToolResultStatus::Error,
            format!("{output}\nCommand timed out after {seconds} seconds"),
        ),
        CommandOutcome::Cancelled => (
            ToolResultStatus::Cancelled,
            format!("{output}\nCommand cancelled"),
        ),
    };
    ToolResult {
        call_id: call.id.clone(),
        status,
        content,
        truncated: result.truncated,
    }
}

#[cfg(test)]
mod tests;
