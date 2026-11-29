use crate::{AgentContinuation, RetrySchedule, TokenUsage, ToolCall, ToolResult};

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
    MainThreadToolRequested {
        call: ToolCall,
        continuation: AgentContinuation,
    },
    Complete,
    Failed(String),
}
