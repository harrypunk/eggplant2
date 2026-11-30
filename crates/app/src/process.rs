use std::{path::PathBuf, time::Duration};

use eggplant_agent::CancellationToken;

mod local;
pub use local::LocalCommandExecutor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRequest {
    pub command: String,
    pub cwd: PathBuf,
    pub timeout: Duration,
}

impl CommandRequest {
    pub fn new(
        command: impl Into<String>,
        cwd: PathBuf,
        timeout: Duration,
    ) -> Result<Self, CommandError> {
        let command = command.into();
        if command.trim().is_empty() {
            return Err(CommandError::invalid("command must not be empty"));
        }
        if !cwd.is_absolute() {
            return Err(CommandError::invalid("working directory must be absolute"));
        }
        if timeout.is_zero() {
            return Err(CommandError::invalid("timeout must be greater than zero"));
        }
        Ok(Self {
            command,
            cwd,
            timeout,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    Exit(i32),
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub outcome: CommandOutcome,
    pub output: String,
    pub truncated: bool,
}

impl CommandResult {
    pub fn exit_code(&self) -> Option<i32> {
        match self.outcome {
            CommandOutcome::Exit(code) => Some(code),
            CommandOutcome::TimedOut | CommandOutcome::Cancelled => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    InvalidRequest(String),
    Spawn(String),
    Io(String),
}

impl CommandError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(message) | Self::Spawn(message) | Self::Io(message) => {
                formatter.write_str(message)
            }
        }
    }
}

impl std::error::Error for CommandError {}

/// Consumer-sized process boundary used by the shell tool and headless lifecycle tests.
pub trait CommandExecutor: std::fmt::Debug + Send + Sync {
    fn execute(
        &self,
        request: CommandRequest,
        cancellation: CancellationToken,
    ) -> Result<CommandResult, CommandError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct FakeExecutor;

    impl CommandExecutor for FakeExecutor {
        fn execute(
            &self,
            request: CommandRequest,
            _cancellation: CancellationToken,
        ) -> Result<CommandResult, CommandError> {
            assert_eq!(request.command, "run build");
            Ok(CommandResult {
                outcome: CommandOutcome::Exit(7),
                output: "configuration warning".to_string(),
                truncated: false,
            })
        }
    }

    #[test]
    fn request_and_result_preserve_verification_evidence() {
        let request =
            CommandRequest::new("run build", PathBuf::from("/tmp"), Duration::from_secs(1))
                .unwrap();
        let result = FakeExecutor
            .execute(request, CancellationToken::default())
            .unwrap();

        assert_eq!(result.exit_code(), Some(7));
        assert_eq!(result.output, "configuration warning");
    }

    #[test]
    fn invalid_requests_are_rejected_before_execution() {
        assert!(CommandRequest::new("", PathBuf::from("/tmp"), Duration::from_secs(1)).is_err());
        assert!(
            CommandRequest::new("pwd", PathBuf::from("relative"), Duration::from_secs(1)).is_err()
        );
        assert!(CommandRequest::new("pwd", PathBuf::from("/tmp"), Duration::ZERO).is_err());
    }
}
