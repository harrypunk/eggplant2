//! UI-neutral agent execution, session runtime, and editor-tool boundaries.

mod context;
mod run;
mod runtime;
mod tools;

pub use context::{BufferContext, EditorContext, ToolContext};
pub use run::{AgentRun, MAX_TOOL_OUTPUT, ProviderRound, RoundAction, RoundTerminal, RunProgress};
pub use runtime::{AgentApplyOutcome, AgentRuntime, RunStarted, SessionReset, SessionRestored};
pub use tools::{AgentToolRuntime, ToolPreparation, bound_result, error, truncate_result};
