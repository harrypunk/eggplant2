use super::*;
use crate::registry::AgentTool;

#[derive(Debug)]
struct FakeExecutor {
    result: CommandResult,
}

impl CommandExecutor for FakeExecutor {
    fn execute(
        &self,
        request: CommandRequest,
        _cancellation: CancellationToken,
    ) -> Result<CommandResult, CommandError> {
        assert!(request.cwd.is_absolute());
        Ok(self.result.clone())
    }
}

fn execute(outcome: CommandOutcome) -> Result<PreparedTool, ToolResult> {
    let executor = FakeExecutor {
        result: CommandResult {
            outcome,
            output: "configuration warning".to_string(),
            truncated: false,
        },
    };
    let call = ToolCall {
        id: "bash-1".to_string(),
        name: "bash".to_string(),
        arguments: serde_json::json!({"command":"run build"}).to_string(),
    };
    ShellTool::with_executor(Arc::new(executor)).prepare(
        &call,
        &ToolContext {
            root: std::env::temp_dir(),
            buffers: Vec::new(),
        },
    )
}

#[test]
fn successful_command_returns_actual_output() {
    let Ok(PreparedTool::Immediate(result)) = execute(CommandOutcome::Exit(0)) else {
        panic!("expected immediate result");
    };

    assert_eq!(result.status, ToolResultStatus::Success);
    assert_eq!(result.content, "configuration warning");
}

#[test]
fn nonzero_timeout_and_cancelled_outcomes_remain_distinct() {
    for (outcome, status, message) in [
        (CommandOutcome::Exit(7), ToolResultStatus::Error, "code 7"),
        (
            CommandOutcome::TimedOut,
            ToolResultStatus::Error,
            "timed out",
        ),
        (
            CommandOutcome::Cancelled,
            ToolResultStatus::Cancelled,
            "cancelled",
        ),
    ] {
        let Ok(PreparedTool::Immediate(result)) = execute(outcome) else {
            panic!("expected immediate result");
        };
        assert_eq!(result.status, status);
        assert!(result.content.contains("configuration warning"));
        assert!(result.content.contains(message));
    }
}

#[test]
fn timeout_validation_rejects_unbounded_commands() {
    let call = ToolCall {
        id: "bash-1".to_string(),
        name: "bash".to_string(),
        arguments: serde_json::json!({"command":"sleep 1000", "timeout":1000}).to_string(),
    };
    let tool = ShellTool::new();
    let Ok(PreparedTool::Immediate(result)) = tool.prepare(
        &call,
        &ToolContext {
            root: std::env::temp_dir(),
            buffers: Vec::new(),
        },
    ) else {
        panic!("expected immediate result");
    };

    assert_eq!(result.status, ToolResultStatus::Error);
    assert!(result.content.contains("between 1 and 120"));
    assert_eq!(
        tool.descriptor().concurrency,
        eggplant_agent::ToolConcurrency::Exclusive
    );
}
