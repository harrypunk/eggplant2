//! UI-neutral agent execution, session runtime, and editor-tool boundaries.

mod context;
mod create;
mod editor_host;
mod execution;
mod grep;
mod host;
mod read;
mod registry;
mod run;
mod runtime;
mod scenario;
mod shell;
mod storage;
mod summarize;
mod tools;
mod write;

pub use context::{AgentBufferId, BufferContext, EditorContext, ToolContext};
pub use create::FileCreation;
pub use editor_host::EditorHost;
pub use execution::{
    ToolExecutionContext, ToolExecutionOutcome, ToolExecutionResult, ToolExecutor,
};
pub use grep::{GrepTool, MAX_GREP_MATCHES};
pub use host::{
    AgentChange, AgentEditorError, AgentHost, BufferBinding, CreateTextFile,
    WorkspaceTextReplacement,
};
pub use read::ReadTool;
pub use registry::{
    AgentTool, MainThreadTool, PreparedTool, ToolOutcome, ToolRegistry, ToolRegistryError,
};
pub use run::{AgentRun, MAX_TOOL_OUTPUT, ProviderRound, RoundAction, RoundTerminal, RunProgress};
pub use runtime::{
    AgentApplyOutcome, AgentRuntime, CompactionOutcome, PreparedCompaction, RunStarted,
    SessionReset, SessionRestored,
};
pub use scenario::{AgentScenario, ScenarioError, ScenarioReport, ScenarioRound, ScenarioScript};
pub use shell::ShellTool;
pub use storage::{
    Finalization, FinalizationError, LoadedSession, finalized_run, load_session, load_session_page,
    load_session_with_compactions,
};
pub use summarize::{ConversationSummarizer, Summary, SummaryError, SummaryRequest};
pub use tools::{
    AgentToolRuntime, ImmediateTool, MAX_ARGUMENT_BYTES, MAX_FILE_BYTES, SourceText,
    ToolPreparation, ToolRoundError, bound_result, display_path, error, parse_arguments, resolve,
    source_text, source_text_with_limit, truncate_result,
};
pub use write::{ExactReplacement, FullFileWrite};
