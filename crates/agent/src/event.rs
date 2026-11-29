use crate::{AgentContinuation, AgentError, RetrySchedule, TokenUsage, ToolCall, ToolResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    TextDelta(String),
    ThinkingDelta(String),
    ToolCalls(Vec<ToolCall>),
    ToolExecutionStarted {
        call_id: String,
    },
    ToolResults(Vec<ToolResult>),
    Usage(TokenUsage),
    RetryScheduled(RetrySchedule),
    /// A failed provider attempt that may be retried; not a terminal run failure.
    AttemptFailed(AgentError),
    MainThreadToolRequested {
        call: ToolCall,
        continuation: AgentContinuation,
    },
    /// Immediate tools finished; the owner must resume or compact before the next provider round.
    ContinuationReady {
        continuation: AgentContinuation,
    },
    Complete,
    Failed(String),
}
