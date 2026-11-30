//! Provider-neutral agent session, message, and run-event contracts.
//!
//! This crate intentionally has no editor, terminal, filesystem, or provider SDK
//! dependencies. Frontends own presentation and effect scheduling; providers own
//! model I/O.

mod cancellation;
mod compaction;
mod context;
mod error;
mod event;
mod message;
mod provider;
mod request;
mod retry;
mod run;
mod session;
mod thinking;
mod timeline;
mod tool;
mod usage;

pub use cancellation::{CancellationToken, CancellationWait};
pub use compaction::{
    CompactionPlan, CompactionReason, CompactionSettings, CompactionSummary, plan_compaction,
};
pub use context::{
    BoundedContext, ContextCapacity, ContextMeasurement, ContextProjection,
    ConversationContextPolicy, ConversationTurn, EstimatedTokens, FullContext, RequestContext,
    TokenEstimator, TokenInput,
};
pub use error::{AgentError, AgentErrorKind};
pub use event::AgentEvent;
pub use message::{ChatMessage, MessagePart, MessageRole, ProviderMessage, ProviderMessageRole};
pub use provider::{AgentEventSink, AgentProvider, AgentStreamFuture};
pub use request::{AgentRequest, DEFAULT_AGENT_INSTRUCTIONS};
pub use retry::{
    RetryDecision, RetryErrorClassifier, RetryExecutor, RetryOutcome, RetryPolicy, RetrySchedule,
    RetryWaitFuture, RetryWaitOutcome, RetryWaiter, StructuredErrorClassifier,
};
pub use run::{AgentContinuation, AgentRun, RunId, RunStatus, SessionId};
pub use session::{AgentSession, SessionRestoreError, SessionSnapshot};
pub use thinking::{ThinkingId, ThinkingOption};
pub use timeline::{AgentTimelineEntry, agent_timeline};
pub use tool::{
    ToolCall, ToolConcurrency, ToolDescriptor, ToolEvent, ToolExecutionState, ToolId, ToolResult,
    ToolResultStatus,
};
pub use usage::TokenUsage;
