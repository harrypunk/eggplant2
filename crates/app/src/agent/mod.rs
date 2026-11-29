//! UI-neutral agent execution and editor-tool boundaries.

mod context;
mod run;
mod tools;

pub use context::{BufferContext, ToolContext};
pub use run::{AgentRun, MAX_TOOL_OUTPUT, ProviderRound, RoundAction, RoundTerminal, RunProgress};
pub use tools::{AgentToolRuntime, ToolPreparation, bound_result, error, truncate_result};
