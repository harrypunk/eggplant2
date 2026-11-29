use std::sync::Arc;

use eggplant_agent::{
    AgentError, AgentEvent, AgentProvider, AgentRequest, CancellationToken, ConversationTurn,
    RetryErrorClassifier, RetryExecutor, RetryOutcome, RetrySchedule, StructuredErrorClassifier,
    TokenUsage,
};

const MAX_INPUT_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const TOOL_RESULT_MAX_CHARS: usize = 2000;

const SYSTEM_INSTRUCTIONS: &str = "You are a context summarization assistant. Summarize the supplied conversation for a later coding-agent request. Do not continue the conversation, answer its questions, or call tools. Use only explicitly supplied facts and confirmed effects.";

#[derive(Debug, Clone)]
pub struct SummaryRequest {
    pub turns: Vec<ConversationTurn>,
    pub previous_summary: Option<String>,
    pub instructions: Option<String>,
    pub cancellation: CancellationToken,
}

impl SummaryRequest {
    pub fn new(turns: Vec<ConversationTurn>, cancellation: CancellationToken) -> Self {
        Self {
            turns,
            previous_summary: None,
            instructions: None,
            cancellation,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub text: String,
    pub usage: Option<TokenUsage>,
    pub retries: Vec<RetrySchedule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryError {
    Provider(AgentError),
    Cancelled,
    ToolCall,
    Empty,
    IncompleteStream,
    InputLimit,
    OutputLimit,
    Storage(String),
}

impl std::fmt::Display for SummaryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider(error) => error.fmt(formatter),
            Self::Cancelled => formatter.write_str("summarization cancelled"),
            Self::ToolCall => formatter.write_str("summarization attempted to call a tool"),
            Self::Empty => formatter.write_str("summarization returned no content"),
            Self::IncompleteStream => {
                formatter.write_str("summarization stream ended before completion")
            }
            Self::InputLimit => formatter.write_str("summarization input exceeds the byte limit"),
            Self::OutputLimit => formatter.write_str("summarization output exceeds the byte limit"),
            Self::Storage(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for SummaryError {}

#[derive(Debug)]
struct SummaryClassifier(StructuredErrorClassifier);

impl RetryErrorClassifier<SummaryError> for SummaryClassifier {
    fn is_retryable(&self, error: &SummaryError) -> bool {
        match error {
            SummaryError::Provider(error) => self.0.is_retryable(error),
            _ => false,
        }
    }

    fn retry_after(&self, error: &SummaryError) -> Option<std::time::Duration> {
        match error {
            SummaryError::Provider(error) => self.0.retry_after(error),
            _ => None,
        }
    }
}

/// Provider-neutral summarization with no session or terminal ownership.
pub struct ConversationSummarizer {
    provider: Arc<dyn AgentProvider>,
    retry: Arc<RetryExecutor>,
}

impl ConversationSummarizer {
    pub fn new(provider: Arc<dyn AgentProvider>, retry: Arc<RetryExecutor>) -> Self {
        Self { provider, retry }
    }

    pub async fn summarize(&self, request: SummaryRequest) -> Result<Summary, SummaryError> {
        let cancellation = request.cancellation.clone();
        let mut retries = Vec::new();
        match self
            .retry
            .execute(
                || self.attempt(&request, cancellation.clone()),
                &SummaryClassifier(StructuredErrorClassifier),
                cancellation.clone(),
                |schedule| retries.push(schedule),
            )
            .await
        {
            RetryOutcome::Success(mut summary) => {
                summary.retries = retries;
                Ok(summary)
            }
            RetryOutcome::Failure(error) => Err(error),
            RetryOutcome::Cancelled => Err(SummaryError::Cancelled),
        }
    }

    async fn attempt(
        &self,
        request: &SummaryRequest,
        cancellation: CancellationToken,
    ) -> Result<Summary, SummaryError> {
        let prompt = summary_prompt(request)?;
        let request = AgentRequest::new(prompt, cancellation)
            .without_tools()
            .with_instructions(SYSTEM_INSTRUCTIONS.to_string());
        let mut attempt = SummaryAttempt::default();
        self.provider
            .stream(request, Box::new(|event| attempt.observe(event)))
            .await
            .map_err(SummaryError::Provider)?;
        attempt.finish()
    }
}

#[derive(Default)]
struct SummaryAttempt {
    text: String,
    usage: Option<TokenUsage>,
    complete: bool,
    failed: Option<SummaryError>,
}

impl SummaryAttempt {
    fn observe(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::TextDelta(delta) => {
                if self.text.len().saturating_add(delta.len()) > MAX_OUTPUT_BYTES {
                    self.failed = Some(SummaryError::OutputLimit);
                } else {
                    self.text.push_str(&delta);
                }
            }
            AgentEvent::Usage(usage) => self.usage = Some(usage),
            AgentEvent::Complete => self.complete = true,
            AgentEvent::AttemptFailed(error) => {
                self.failed = Some(SummaryError::Provider(error));
            }
            AgentEvent::Failed(error) => {
                self.failed = Some(SummaryError::Provider(AgentError::provider(error)));
            }
            AgentEvent::ToolCalls(_)
            | AgentEvent::MainThreadToolRequested { .. }
            | AgentEvent::ContinuationReady { .. } => {
                self.failed = Some(SummaryError::ToolCall);
            }
            AgentEvent::ThinkingDelta(_)
            | AgentEvent::ToolExecutionStarted { .. }
            | AgentEvent::ToolResults(_)
            | AgentEvent::RetryScheduled(_) => {}
        }
    }

    fn finish(self) -> Result<Summary, SummaryError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !self.complete {
            return Err(SummaryError::IncompleteStream);
        }
        if self.text.trim().is_empty() {
            return Err(SummaryError::Empty);
        }
        Ok(Summary {
            text: self.text,
            usage: self.usage,
            retries: Vec::new(),
        })
    }
}

fn summary_prompt(request: &SummaryRequest) -> Result<String, SummaryError> {
    let history = request
        .turns
        .iter()
        .flat_map(serialize_turn)
        .collect::<Vec<_>>()
        .join("\n\n");
    let previous = request.previous_summary.as_ref().map(|summary| {
        format!("Previous summary to preserve and update:\n<previous-summary>\n{summary}\n</previous-summary>")
    });
    let instructions = request
        .instructions
        .as_ref()
        .map(|instructions| format!("Additional summarization focus:\n{instructions}"));
    let prompt = previous
        .into_iter()
        .chain([history])
        .chain(instructions)
        .collect::<Vec<_>>()
        .join("\n\n");
    if prompt.len() > MAX_INPUT_BYTES {
        return Err(SummaryError::InputLimit);
    }
    Ok(prompt)
}

fn serialize_turn(turn: &ConversationTurn) -> Vec<String> {
    let tools = turn
        .tool_calls
        .iter()
        .map(|call| format!("[Assistant tool call]: {}({})", call.name, call.arguments));
    let results = turn.tool_results.iter().map(|result| {
        let content = result
            .content
            .chars()
            .take(TOOL_RESULT_MAX_CHARS)
            .collect::<String>();
        let marker = if result.content.chars().count() > TOOL_RESULT_MAX_CHARS {
            "\n[truncated]"
        } else {
            ""
        };
        format!("[Tool result]: {content}{marker}")
    });
    [
        format!("[User]: {}", turn.user),
        format!("[Assistant]: {}", turn.answer),
    ]
    .into_iter()
    .chain(tools)
    .chain(results)
    .collect()
}

#[cfg(test)]
mod tests;
