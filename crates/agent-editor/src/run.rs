use std::sync::Arc;

use eggplant_agent::{
    AgentContinuation, AgentError, AgentEvent, AgentProvider, AgentRequest, CancellationToken,
    ProviderMessage, RetryErrorClassifier, RetryExecutor, RetryOutcome, RunId,
    StructuredErrorClassifier, ToolResult, ToolResultStatus,
};

use super::{AgentToolRuntime, ToolContext, ToolPreparation, ToolRoundError};

pub const MAX_TOOL_OUTPUT: usize = 100 * 1024;

pub struct AgentRun {
    pub run_id: RunId,
    pub prompt: String,
    pub cancellation: CancellationToken,
    pub provider: Arc<dyn AgentProvider>,
    pub tools: Arc<dyn AgentToolRuntime>,
    pub context: ToolContext,
    pub progress: RunProgress,
    pub retry: Arc<RetryExecutor>,
}

#[derive(Clone, Default)]
pub struct RunProgress {
    pub step: usize,
    pub history: Vec<ProviderMessage>,
    /// Number of leading messages belonging to earlier runs.
    pub history_base: usize,
    pub tool_calls: usize,
    pub tool_output: usize,
    pub thinking_id: Option<eggplant_agent::ThinkingId>,
}

#[derive(Default)]
pub struct ProviderRound {
    pub text: String,
    pub calls: Vec<eggplant_agent::ToolCall>,
    pub terminal: Option<RoundTerminal>,
    pub observed_event: bool,
}

pub enum RoundTerminal {
    Complete,
    Failed(AgentError),
}

struct RoundFailure {
    error: AgentError,
    round: ProviderRound,
}

type EventSink = dyn FnMut(AgentEvent) + Send + 'static;
type SharedEventSink<'a> = Arc<std::sync::Mutex<&'a mut EventSink>>;

fn forward_event(emit: &SharedEventSink<'_>, event: AgentEvent) {
    // Providers invoke this synchronously. The lock never crosses an `.await`.
    let mut emit = emit
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (**emit)(event);
}

#[derive(Debug)]
struct AttemptClassifier(StructuredErrorClassifier);

impl RetryErrorClassifier<Box<RoundFailure>> for AttemptClassifier {
    fn is_retryable(&self, failure: &Box<RoundFailure>) -> bool {
        self.0.is_retryable(&failure.error)
    }

    fn retry_after(&self, failure: &Box<RoundFailure>) -> Option<std::time::Duration> {
        self.0.retry_after(&failure.error)
    }
}

pub enum RoundAction {
    Stop(Option<AgentEvent>),
    Tools(RunProgress, Vec<eggplant_agent::ToolCall>),
}

enum ToolExecution {
    Results(Vec<ToolResult>),
    MainThread(eggplant_agent::ToolCall),
}

impl ProviderRound {
    fn apply(self, event: AgentEvent) -> (Self, Option<AgentEvent>) {
        match self.terminal.as_ref() {
            Some(_) => (self, None),
            None => match event {
                AgentEvent::TextDelta(delta) => (
                    Self {
                        text: self.text + delta.as_str(),
                        ..self
                    },
                    Some(AgentEvent::TextDelta(delta)),
                ),
                AgentEvent::ThinkingDelta(delta) => (self, Some(AgentEvent::ThinkingDelta(delta))),
                AgentEvent::ToolCalls(calls) => (
                    Self {
                        calls: self.calls.into_iter().chain(calls).collect(),
                        ..self
                    },
                    None,
                ),
                AgentEvent::Usage(usage) => (self, Some(AgentEvent::Usage(usage))),
                AgentEvent::ToolExecutionStarted { call_id } => {
                    (self, Some(AgentEvent::ToolExecutionStarted { call_id }))
                }
                AgentEvent::Complete => (
                    Self {
                        terminal: Some(RoundTerminal::Complete),
                        ..self
                    },
                    None,
                ),
                AgentEvent::AttemptFailed(error) => (
                    Self {
                        terminal: Some(RoundTerminal::Failed(error)),
                        ..self
                    },
                    None,
                ),
                AgentEvent::Failed(error) => (
                    Self {
                        terminal: Some(RoundTerminal::Failed(AgentError::provider(error))),
                        ..self
                    },
                    None,
                ),
                AgentEvent::ToolResults(_)
                | AgentEvent::RetryScheduled(_)
                | AgentEvent::MainThreadToolRequested { .. }
                | AgentEvent::ContinuationReady { .. } => (self, None),
            },
        }
    }

    fn observe(&mut self, event: AgentEvent) -> Option<AgentEvent> {
        // Conservatively disable retry after any provider event, including an empty delta.
        self.observed_event = true;
        let (next, outgoing) = std::mem::take(self).apply(event);
        *self = next;
        outgoing
    }

    fn finish(self, result: Result<(), AgentError>) -> Result<Self, Box<RoundFailure>> {
        match result {
            Err(error) => Err(Box::new(RoundFailure { error, round: self })),
            Ok(()) => match &self.terminal {
                Some(RoundTerminal::Failed(error)) => Err(Box::new(RoundFailure {
                    error: error.clone(),
                    round: self,
                })),
                Some(RoundTerminal::Complete) => Ok(self),
                // EOF without an explicit terminal event is a failed attempt, never success.
                None => Err(Box::new(RoundFailure {
                    error: AgentError::incomplete_stream("provider stream ended before completion"),
                    round: self,
                })),
            },
        }
    }
}

impl RunProgress {
    pub fn request(&self, prompt: &str, cancellation: CancellationToken) -> AgentRequest {
        let request = match self.step {
            0 => AgentRequest::new(prompt.to_string(), cancellation)
                .with_prior_history(self.history.clone()),
            _ => AgentRequest::follow_up(self.history.clone(), cancellation),
        };
        match self.thinking_id.as_ref() {
            Some(id) => request.with_thinking_id(id.clone()),
            None => request,
        }
    }

    pub fn prepare(
        self,
        prompt: &str,
        round: ProviderRound,
        result: Result<(), AgentError>,
        cancelled: bool,
        tools: &dyn AgentToolRuntime,
    ) -> RoundAction {
        let ProviderRound {
            text,
            calls,
            terminal,
            observed_event: _,
        } = round;
        let failure = result
            .err()
            .map(|error| error.into_message())
            .or(match terminal {
                Some(RoundTerminal::Failed(error)) => Some(error.into_message()),
                Some(RoundTerminal::Complete) => None,
                None if cancelled => None,
                None => Some("provider stream ended before completion".to_string()),
            });
        match (failure, cancelled, calls.is_empty()) {
            (Some(error), _, _) => RoundAction::Stop(Some(AgentEvent::Failed(error))),
            (None, true, _) => RoundAction::Stop(None),
            (None, false, true) => RoundAction::Stop(Some(AgentEvent::Complete)),
            (None, false, false) => match tools.validate_round(&calls) {
                Err(error @ ToolRoundError::InvalidCall) => {
                    RoundAction::Stop(Some(AgentEvent::Failed(error.to_string())))
                }
                Ok(()) | Err(ToolRoundError::ExclusiveBatch) => {
                    match self.record_tool_round(prompt, text, calls.clone()) {
                        Ok(progress) => RoundAction::Tools(progress, calls),
                        Err(error) => RoundAction::Stop(Some(AgentEvent::Failed(error))),
                    }
                }
            },
        }
    }

    pub fn with_tool_round(
        self,
        prompt: &str,
        text: String,
        calls: Vec<eggplant_agent::ToolCall>,
        tools: &dyn AgentToolRuntime,
    ) -> Result<Self, String> {
        tools
            .validate_round(&calls)
            .map_err(|error| error.to_string())?;
        self.record_tool_round(prompt, text, calls)
    }

    fn record_tool_round(
        self,
        prompt: &str,
        text: String,
        calls: Vec<eggplant_agent::ToolCall>,
    ) -> Result<Self, String> {
        let Self {
            step,
            history,
            history_base,
            tool_calls,
            tool_output,
            thinking_id,
        } = self;
        require(tool_output < MAX_TOOL_OUTPUT, "tool output limit reached")?;
        let history = match step {
            0 => history
                .into_iter()
                .chain([ProviderMessage::user(prompt.to_string())])
                .collect(),
            _ => history,
        };
        let tool_calls = tool_calls + calls.len();
        Ok(Self {
            step: step + 1,
            history: history
                .into_iter()
                .chain([ProviderMessage::assistant(text, calls)])
                .collect(),
            history_base,
            tool_calls,
            tool_output,
            thinking_id,
        })
    }

    pub fn with_results(self, results: Vec<ToolResult>) -> Self {
        let Self {
            step,
            history,
            history_base,
            tool_calls,
            tool_output,
            thinking_id,
        } = self;
        let output = results
            .iter()
            .map(|result| result.content.len())
            .sum::<usize>();
        Self {
            step,
            history: history
                .into_iter()
                .chain(
                    results
                        .into_iter()
                        .map(|result| ProviderMessage::tool(result.call_id, result.content)),
                )
                .collect(),
            history_base,
            tool_calls,
            tool_output: tool_output.saturating_add(output),
            thinking_id,
        }
    }

    /// Replace only earlier-run history after compaction; keep this run's tool evidence intact.
    pub fn rebase_history(self, prefix: Vec<ProviderMessage>) -> Self {
        let Self {
            step,
            history,
            history_base,
            tool_calls,
            tool_output,
            thinking_id,
        } = self;
        let active = history.into_iter().skip(history_base);
        let history_base = prefix.len();
        Self {
            step,
            history: prefix.into_iter().chain(active).collect(),
            history_base,
            tool_calls,
            tool_output,
            thinking_id,
        }
    }
}

impl From<RunProgress> for AgentContinuation {
    fn from(progress: RunProgress) -> Self {
        Self {
            step: progress.step,
            history: progress.history,
            history_base: progress.history_base,
            tool_calls: progress.tool_calls,
            tool_output: progress.tool_output,
        }
    }
}

impl From<AgentContinuation> for RunProgress {
    fn from(continuation: AgentContinuation) -> Self {
        Self {
            step: continuation.step,
            history: continuation.history,
            history_base: continuation.history_base,
            tool_calls: continuation.tool_calls,
            tool_output: continuation.tool_output,
            thinking_id: None,
        }
    }
}

fn require(condition: bool, message: &str) -> Result<(), String> {
    condition.then_some(()).ok_or_else(|| message.to_string())
}

impl AgentRun {
    pub async fn drive(self, mut emit: impl FnMut(AgentEvent) + Send + 'static) {
        self.drive_round(self.progress.clone(), &mut emit).await;
    }

    async fn drive_round(
        &self,
        progress: RunProgress,
        emit: &mut (impl FnMut(AgentEvent) + Send + 'static),
    ) {
        let request = progress.request(&self.prompt, self.cancellation.clone());
        let (result, round) = self.stream_round(request, emit).await;
        match progress.prepare(
            &self.prompt,
            round,
            result,
            self.cancellation.is_cancelled(),
            self.tools.as_ref(),
        ) {
            RoundAction::Stop(event) => event.into_iter().for_each(&mut *emit),
            RoundAction::Tools(progress, calls) => {
                emit(AgentEvent::ToolCalls(calls.clone()));
                calls.iter().for_each(|call| {
                    emit(AgentEvent::ToolExecutionStarted {
                        call_id: call.id.clone(),
                    });
                });
                match self.execute_calls(&calls, progress.tool_output) {
                    ToolExecution::Results(results) => {
                        emit(AgentEvent::ToolResults(results.clone()));
                        if !self.cancellation.is_cancelled() {
                            emit(AgentEvent::ContinuationReady {
                                continuation: progress.with_results(results).into(),
                            });
                        }
                    }
                    ToolExecution::MainThread(call) => {
                        emit(AgentEvent::MainThreadToolRequested {
                            call,
                            continuation: progress.into(),
                        });
                    }
                }
            }
        }
    }

    async fn stream_attempt(
        &self,
        request: AgentRequest,
        emit: SharedEventSink<'_>,
    ) -> Result<ProviderRound, Box<RoundFailure>> {
        let mut round = ProviderRound::default();
        let result = self
            .provider
            .stream(
                request,
                Box::new(|event| {
                    round
                        .observe(event)
                        .into_iter()
                        .for_each(|event| forward_event(&emit, event));
                }),
            )
            .await;
        let outcome = round.finish(result);
        if let Err(failure) = &outcome {
            forward_event(&emit, AgentEvent::AttemptFailed(failure.error.clone()));
        }
        outcome
    }

    async fn stream_round(
        &self,
        request: AgentRequest,
        emit: &mut (impl FnMut(AgentEvent) + Send + 'static),
    ) -> (Result<(), AgentError>, ProviderRound) {
        // Only the sink is shared between sequential attempts; every attempt owns a fresh round.
        let emit: SharedEventSink<'_> = Arc::new(std::sync::Mutex::new(emit));
        let retry_events = emit.clone();
        let on_retry = move |schedule| {
            forward_event(&retry_events, AgentEvent::RetryScheduled(schedule));
        };
        let classifier = AttemptClassifier(StructuredErrorClassifier);
        let outcome = self
            .retry
            .execute(
                || self.stream_attempt(request.clone(), emit.clone()),
                &classifier,
                self.cancellation.clone(),
                on_retry,
            )
            .await;
        match outcome {
            RetryOutcome::Success(round) => (Ok(()), round),
            RetryOutcome::Failure(failure) => {
                let RoundFailure { error, round } = *failure;
                (Err(error), round)
            }
            // Cancellation is already reflected by the run token; partial events were forwarded.
            RetryOutcome::Cancelled => (Ok(()), ProviderRound::default()),
        }
    }

    fn execute_calls(
        &self,
        calls: &[eggplant_agent::ToolCall],
        output_used: usize,
    ) -> ToolExecution {
        match calls {
            [call] if !self.cancellation.is_cancelled() => {
                match self.tools.prepare_with_cancellation(
                    call,
                    &self.context,
                    self.cancellation.clone(),
                ) {
                    ToolPreparation::MainThread => ToolExecution::MainThread(call.clone()),
                    ToolPreparation::Immediate(result) => {
                        ToolExecution::Results(vec![super::tools::bound_result(
                            result,
                            MAX_TOOL_OUTPUT.saturating_sub(output_used),
                        )])
                    }
                }
            }
            _ => ToolExecution::Results(
                calls
                    .iter()
                    .map(|call| match self.cancellation.is_cancelled() {
                        true => ToolResult {
                            call_id: call.id.clone(),
                            status: ToolResultStatus::Cancelled,
                            content: "cancelled".to_string(),
                            truncated: false,
                        },
                        false => match self.tools.prepare_with_cancellation(
                            call,
                            &self.context,
                            self.cancellation.clone(),
                        ) {
                            ToolPreparation::Immediate(result) => result,
                            ToolPreparation::MainThread => super::tools::error(
                                call,
                                "main-thread tool must be the only call in its round".to_string(),
                            ),
                        },
                    })
                    .scan(output_used, |used, result| {
                        let result = super::tools::bound_result(
                            result,
                            MAX_TOOL_OUTPUT.saturating_sub(*used),
                        );
                        *used = used.saturating_add(result.content.len());
                        Some(result)
                    })
                    .collect(),
            ),
        }
    }
}
