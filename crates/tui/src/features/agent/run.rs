use std::{future::Future, pin::Pin, sync::Arc};

use eggplant_agent::{
    AgentContinuation, AgentError, AgentEvent, AgentProvider, AgentRequest, CancellationToken,
    ProviderMessage, RetryErrorClassifier, RetryExecutor, RetryOutcome, RunId,
    StructuredErrorClassifier, ToolResult, ToolResultStatus,
};

use super::{EditorContext, registry::ToolRegistry, tools::ToolContext};
use crate::manager::effect::{FeatureCompletion, FeatureEffect};

/// Identity and lifecycle data owned by one foreground provider run.
#[derive(Debug)]
pub(crate) struct AgentRunState {
    id: RunId,
    started_at: i64,
    editor_context: Option<EditorContext>,
    cancellation: CancellationToken,
    suspension: Option<AgentContinuation>,
}

impl AgentRunState {
    pub(crate) fn new(id: RunId, started_at: i64, editor_context: Option<EditorContext>) -> Self {
        Self {
            id,
            started_at,
            editor_context,
            cancellation: CancellationToken::default(),
            suspension: None,
        }
    }

    fn matches(&self, run_id: RunId) -> bool {
        self.id == run_id
    }

    pub(crate) fn started_at(&self, run_id: RunId) -> Option<i64> {
        self.matches(run_id).then_some(self.started_at)
    }

    pub(crate) fn editor_context(&self, run_id: RunId) -> Option<&EditorContext> {
        self.matches(run_id)
            .then_some(self.editor_context.as_ref())
            .flatten()
    }

    pub(crate) fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub(crate) fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub(crate) fn suspend(&mut self, run_id: RunId, continuation: AgentContinuation) {
        if self.matches(run_id) {
            self.suspension = Some(continuation);
        }
    }

    pub(crate) fn take_suspension(&mut self, run_id: RunId) -> Option<AgentContinuation> {
        self.matches(run_id)
            .then_some(self.suspension.take())
            .flatten()
    }

    pub(crate) fn clear_suspension(&mut self) {
        self.suspension = None;
    }
}

pub(crate) const MAX_TOOL_OUTPUT: usize = 100 * 1024;

pub(crate) struct ProviderAgentRun {
    pub(crate) run_id: RunId,
    pub(crate) prompt: String,
    pub(crate) cancellation: CancellationToken,
    pub(crate) provider: Arc<dyn AgentProvider>,
    pub(crate) tools: Arc<ToolRegistry>,
    pub(crate) context: ToolContext,
    pub(crate) progress: RunProgress,
    pub(crate) retry: Arc<RetryExecutor>,
}

#[derive(Clone, Default)]
pub(crate) struct RunProgress {
    pub(crate) step: usize,
    pub(crate) history: Vec<ProviderMessage>,
    pub(crate) tool_calls: usize,
    pub(crate) tool_output: usize,
    pub(crate) thinking_id: Option<eggplant_agent::ThinkingId>,
}

#[derive(Default)]
pub(crate) struct ProviderRound {
    pub(crate) text: String,
    pub(crate) calls: Vec<eggplant_agent::ToolCall>,
    pub(crate) terminal: Option<RoundTerminal>,
    pub(crate) observed_event: bool,
}

pub(crate) enum RoundTerminal {
    Complete,
    Failed(String),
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
struct PreEventClassifier(StructuredErrorClassifier);

impl RetryErrorClassifier<Box<RoundFailure>> for PreEventClassifier {
    fn is_retryable(&self, failure: &Box<RoundFailure>) -> bool {
        !failure.round.observed_event && self.0.is_retryable(&failure.error)
    }

    fn retry_after(&self, failure: &Box<RoundFailure>) -> Option<std::time::Duration> {
        self.0.retry_after(&failure.error)
    }
}

pub(crate) enum RoundAction {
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
                AgentEvent::Complete => (
                    Self {
                        terminal: Some(RoundTerminal::Complete),
                        ..self
                    },
                    None,
                ),
                AgentEvent::Failed(error) => (
                    Self {
                        terminal: Some(RoundTerminal::Failed(error)),
                        ..self
                    },
                    None,
                ),
                AgentEvent::ToolResults(_) | AgentEvent::MainThreadToolRequested { .. } => {
                    (self, None)
                }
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
            // EOF without an explicit terminal event is a failed attempt, never success.
            Ok(()) if self.terminal.is_none() => Err(Box::new(RoundFailure {
                error: AgentError::incomplete_stream("provider stream ended before completion"),
                round: self,
            })),
            Ok(()) => Ok(self),
            Err(error) => Err(Box::new(RoundFailure { error, round: self })),
        }
    }
}

impl RunProgress {
    fn request(&self, prompt: &str, cancellation: CancellationToken) -> AgentRequest {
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

    pub(crate) fn prepare(
        self,
        prompt: &str,
        round: ProviderRound,
        result: Result<(), eggplant_agent::AgentError>,
        cancelled: bool,
        tools: &ToolRegistry,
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
                Some(RoundTerminal::Failed(error)) => Some(error),
                Some(RoundTerminal::Complete) => None,
                None if cancelled => None,
                None => Some("provider stream ended before completion".to_string()),
            });
        match (failure, cancelled, calls.is_empty()) {
            (Some(error), _, _) => RoundAction::Stop(Some(AgentEvent::Failed(error))),
            (None, true, _) => RoundAction::Stop(None),
            (None, false, true) => RoundAction::Stop(Some(AgentEvent::Complete)),
            (None, false, false) => {
                match self.with_tool_round(prompt, text, calls.clone(), tools) {
                    Ok(progress) => RoundAction::Tools(progress, calls),
                    Err(error) => RoundAction::Stop(Some(AgentEvent::Failed(error))),
                }
            }
        }
    }

    fn with_tool_round(
        self,
        prompt: &str,
        text: String,
        calls: Vec<eggplant_agent::ToolCall>,
        tools: &ToolRegistry,
    ) -> Result<Self, String> {
        let Self {
            step,
            history,
            tool_calls,
            tool_output,
            thinking_id,
        } = self;
        require(tool_output < MAX_TOOL_OUTPUT, "tool output limit reached")?;
        tools.validate_round(&calls)?;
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
            tool_calls,
            tool_output,
            thinking_id,
        })
    }

    pub(crate) fn with_results(self, results: Vec<ToolResult>) -> Self {
        let Self {
            step,
            history,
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
            tool_calls,
            tool_output: tool_output.saturating_add(output),
            thinking_id,
        }
    }
}

impl From<RunProgress> for AgentContinuation {
    fn from(progress: RunProgress) -> Self {
        Self {
            step: progress.step,
            history: progress.history,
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
            tool_calls: continuation.tool_calls,
            tool_output: continuation.tool_output,
            thinking_id: None,
        }
    }
}

fn require(condition: bool, message: &str) -> Result<(), String> {
    condition.then_some(()).ok_or_else(|| message.to_string())
}

impl ProviderAgentRun {
    async fn drive(self, mut emit: impl FnMut(AgentEvent) + Send + 'static) {
        self.drive_round(self.progress.clone(), &mut emit).await;
    }

    fn drive_round<'a>(
        &'a self,
        progress: RunProgress,
        emit: &'a mut (impl FnMut(AgentEvent) + Send + 'static),
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let request = progress.request(&self.prompt, self.cancellation.clone());
            let (result, round) = self.stream_round(request, emit).await;
            match progress.prepare(
                &self.prompt,
                round,
                result,
                self.cancellation.is_cancelled(),
                &self.tools,
            ) {
                RoundAction::Stop(event) => event.into_iter().for_each(&mut *emit),
                RoundAction::Tools(progress, calls) => {
                    emit(AgentEvent::ToolCalls(calls.clone()));
                    match self.execute_calls(&calls, progress.tool_output) {
                        ToolExecution::Results(results) => {
                            emit(AgentEvent::ToolResults(results.clone()));
                            match self.cancellation.is_cancelled() {
                                true => {}
                                false => {
                                    self.drive_round(progress.with_results(results), emit).await;
                                }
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
        })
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
        round.finish(result)
    }

    async fn stream_round(
        &self,
        request: AgentRequest,
        emit: &mut (impl FnMut(AgentEvent) + Send + 'static),
    ) -> (Result<(), AgentError>, ProviderRound) {
        // Only the sink is shared between sequential attempts; every attempt owns a fresh round.
        let emit: SharedEventSink<'_> = Arc::new(std::sync::Mutex::new(emit));
        let classifier = PreEventClassifier(StructuredErrorClassifier);
        let outcome = self
            .retry
            .execute(
                || self.stream_attempt(request.clone(), emit.clone()),
                &classifier,
                self.cancellation.clone(),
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
                match self.tools.prepare(call, &self.context) {
                    super::registry::PreparedTool::MainThread(_) => {
                        ToolExecution::MainThread(call.clone())
                    }
                    super::registry::PreparedTool::Immediate(result) => {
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
                        false => match self.tools.prepare(call, &self.context) {
                            super::registry::PreparedTool::Immediate(result) => result,
                            super::registry::PreparedTool::MainThread(_) => super::tools::error(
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

impl FeatureEffect for ProviderAgentRun {
    fn perform(self: Box<Self>) -> crate::data_object::Message {
        let run_id = self.run_id;
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let output = events.clone();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("agent runtime must build")
            .block_on(self.drive(move |event| {
                if let Ok(mut current) = output.lock() {
                    current.push(event);
                }
            }));
        let events = events.lock().unwrap().clone();
        crate::data_object::Message::FeatureCompletion(FeatureCompletion::new(AgentCompletion {
            run_id,
            events,
        }))
    }

    fn execute(
        self: Box<Self>,
        sender: tokio::sync::mpsc::UnboundedSender<crate::data_object::Message>,
    ) {
        tokio::spawn(async move {
            let run_id = self.run_id;
            let event_sender = sender.clone();
            self.drive(move |event| {
                let _ = event_sender.send(crate::data_object::Message::FeatureCompletion(
                    FeatureCompletion::new(AgentCompletion {
                        run_id,
                        events: vec![event],
                    }),
                ));
            })
            .await;
        });
    }
}

pub(crate) struct AgentCompletion {
    pub(crate) run_id: RunId,
    pub(crate) events: Vec<AgentEvent>,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use eggplant_agent::RunStatus;
    use tokio::sync::Notify;

    use super::*;
    use crate::{data_object::Model, manager::message_manager::MessageManager};

    #[derive(Debug)]
    struct ControlledProvider {
        resume: Arc<Notify>,
    }

    impl AgentProvider for ControlledProvider {
        fn stream<'a>(
            &'a self,
            _request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> Pin<Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>>
        {
            Box::pin(async move {
                on_event(AgentEvent::TextDelta("hello".to_string()));
                self.resume.notified().await;
                on_event(AgentEvent::TextDelta(" world".to_string()));
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    async fn receive(
        receiver: &mut tokio::sync::mpsc::UnboundedReceiver<crate::data_object::Message>,
    ) -> crate::data_object::Message {
        tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .expect("provider event should arrive")
            .expect("provider channel should remain open")
    }

    #[test]
    fn request_preserves_dynamic_thinking_id_through_tool_progress() {
        let progress = RunProgress {
            thinking_id: Some(eggplant_agent::ThinkingId::new("medium2026")),
            ..RunProgress::default()
        };

        let request = progress.request("question", CancellationToken::default());
        assert_eq!(
            request.thinking_id,
            Some(eggplant_agent::ThinkingId::new("medium2026"))
        );
        let progress = progress.with_results(Vec::new());
        assert_eq!(
            progress.thinking_id,
            Some(eggplant_agent::ThinkingId::new("medium2026"))
        );
    }

    #[test]
    fn unterminated_round_fails_instead_of_completing() {
        let action = RunProgress::default().prepare(
            "question",
            ProviderRound::default(),
            Ok(()),
            false,
            &ToolRegistry::standard(),
        );

        match action {
            RoundAction::Stop(Some(AgentEvent::Failed(error))) => {
                assert_eq!(error, "provider stream ended before completion");
            }
            _ => panic!("unterminated provider stream must fail"),
        }
    }

    #[test]
    fn unterminated_round_never_executes_queued_tool_calls() {
        let round = ProviderRound {
            text: "partial".to_string(),
            calls: vec![eggplant_agent::ToolCall {
                id: "read-1".to_string(),
                name: "read".to_string(),
                arguments: r#"{"path":"main.rs"}"#.to_string(),
            }],
            terminal: None,
            observed_event: false,
        };

        let action = RunProgress::default().prepare(
            "question",
            round,
            Ok(()),
            false,
            &ToolRegistry::standard(),
        );

        assert!(matches!(
            action,
            RoundAction::Stop(Some(AgentEvent::Failed(error)))
                if error == "provider stream ended before completion"
        ));
    }

    #[test]
    fn prior_history_and_current_prompt_survive_the_first_tool_round() {
        let prior = vec![
            ProviderMessage::user("earlier question".to_string()),
            ProviderMessage::assistant("earlier answer".to_string(), Vec::new()),
        ];
        let progress = RunProgress {
            history: prior.clone(),
            ..RunProgress::default()
        };
        let initial = progress.request("current question", CancellationToken::default());
        assert_eq!(initial.prompt, "current question");
        assert_eq!(initial.history, prior);

        let call = eggplant_agent::ToolCall {
            id: "read-1".to_string(),
            name: "read".to_string(),
            arguments: "{}".to_string(),
        };
        let progress = progress
            .with_tool_round(
                "current question",
                "reading".to_string(),
                vec![call.clone()],
                &ToolRegistry::standard(),
            )
            .unwrap()
            .with_results(vec![ToolResult {
                call_id: call.id.clone(),
                status: ToolResultStatus::Success,
                content: "contents".to_string(),
                truncated: false,
            }]);
        let follow_up = progress.request("", CancellationToken::default());

        assert!(follow_up.prompt.is_empty());
        assert_eq!(
            follow_up.history,
            vec![
                ProviderMessage::user("earlier question".to_string()),
                ProviderMessage::assistant("earlier answer".to_string(), Vec::new()),
                ProviderMessage::user("current question".to_string()),
                ProviderMessage::assistant("reading".to_string(), vec![call]),
                ProviderMessage::tool("read-1".to_string(), "contents".to_string()),
            ]
        );
    }

    #[derive(Debug, Clone, Copy)]
    enum FirstAttempt {
        HttpFailure,
        EmptyEof,
        FailureAfterText,
    }

    #[derive(Debug)]
    struct RetryProvider {
        first: FirstAttempt,
        attempts: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl AgentProvider for RetryProvider {
        fn stream<'a>(
            &'a self,
            _request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
            Box::pin(async move {
                if self
                    .attempts
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    == 0
                {
                    match self.first {
                        FirstAttempt::HttpFailure => {
                            return Err(AgentError::http(503, "service unavailable"));
                        }
                        FirstAttempt::EmptyEof => return Ok(()),
                        FirstAttempt::FailureAfterText => {
                            on_event(AgentEvent::TextDelta("partial".to_string()));
                            return Err(AgentError::transport("stream failed"));
                        }
                    }
                }
                on_event(AgentEvent::TextDelta("recovered".to_string()));
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    async fn drive_retry(first: FirstAttempt) -> (Vec<AgentEvent>, usize) {
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let run = ProviderAgentRun {
            run_id: RunId(1),
            prompt: "question".to_string(),
            cancellation: CancellationToken::default(),
            provider: Arc::new(RetryProvider {
                first,
                attempts: attempts.clone(),
            }),
            tools: Arc::new(ToolRegistry::standard()),
            context: ToolContext::default(),
            progress: RunProgress::default(),
            retry: Arc::new(RetryExecutor::new(
                eggplant_agent::RetryPolicy {
                    base_delay: Duration::ZERO,
                    max_delay: Duration::ZERO,
                    ..eggplant_agent::RetryPolicy::default()
                },
                Arc::new(super::super::retry::TokioRetryWaiter),
            )),
        };
        run.drive({
            let events = events.clone();
            move |event| events.lock().unwrap().push(event)
        })
        .await;
        let events = events.lock().unwrap().clone();
        (events, attempts.load(std::sync::atomic::Ordering::Relaxed))
    }

    #[tokio::test]
    async fn retries_http_failure_before_any_provider_event() {
        let (events, attempts) = drive_retry(FirstAttempt::HttpFailure).await;

        assert_eq!(attempts, 2);
        assert_eq!(
            events,
            vec![
                AgentEvent::TextDelta("recovered".to_string()),
                AgentEvent::Complete,
            ]
        );
    }

    #[tokio::test]
    async fn retries_empty_stream_that_ends_before_completion() {
        let (events, attempts) = drive_retry(FirstAttempt::EmptyEof).await;

        assert_eq!(attempts, 2);
        assert_eq!(
            events,
            vec![
                AgentEvent::TextDelta("recovered".to_string()),
                AgentEvent::Complete,
            ]
        );
    }

    #[tokio::test]
    async fn never_retries_after_provider_events_were_emitted() {
        let (events, attempts) = drive_retry(FirstAttempt::FailureAfterText).await;

        assert_eq!(attempts, 1);
        assert_eq!(
            events,
            vec![
                AgentEvent::TextDelta("partial".to_string()),
                AgentEvent::Failed("stream failed".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn async_execution_publishes_text_before_the_run_completes() {
        let resume = Arc::new(Notify::new());
        let mut model = Model::default();
        let started = model
            .agent
            .runtime_mut()
            .begin("question".to_string(), None, 1)
            .unwrap();
        let cancellation = model.agent.runtime_mut().begin_cancellation();
        let run = ProviderAgentRun {
            run_id: started.id,
            prompt: "question".to_string(),
            cancellation,
            provider: Arc::new(ControlledProvider {
                resume: resume.clone(),
            }),
            tools: Arc::new(ToolRegistry::standard()),
            context: ToolContext::default(),
            progress: RunProgress::default(),
            retry: model.agent.runtime().retry_executor(),
        };
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        Box::new(run).execute(sender);
        let manager = MessageManager::default();

        manager.update(&mut model, receive(&mut receiver).await);
        assert_eq!(model.agent.session().messages()[1].text, "hello");
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Streaming
        );
        assert!(receiver.try_recv().is_err());

        resume.notify_one();
        manager.update(&mut model, receive(&mut receiver).await);
        assert_eq!(model.agent.session().messages()[1].text, "hello world");
        manager.update(&mut model, receive(&mut receiver).await);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
    }

    #[tokio::test]
    async fn hiding_the_dialog_does_not_fail_an_active_run() {
        let directory = tempfile::tempdir().unwrap();
        let mut model =
            crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
        crate::agent::dialog::open(&mut model);
        let resume = Arc::new(Notify::new());
        let started = model
            .agent
            .runtime_mut()
            .begin("question".to_string(), None, 1)
            .unwrap();
        let cancellation = model.agent.runtime_mut().begin_cancellation();
        let run = ProviderAgentRun {
            run_id: started.id,
            prompt: "question".to_string(),
            cancellation,
            provider: Arc::new(ControlledProvider {
                resume: resume.clone(),
            }),
            tools: Arc::new(ToolRegistry::standard()),
            context: ToolContext::default(),
            progress: RunProgress::default(),
            retry: model.agent.runtime().retry_executor(),
        };
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        Box::new(run).execute(sender);
        let manager = MessageManager::default();

        manager.update(&mut model, receive(&mut receiver).await);
        assert_eq!(model.agent.session().messages()[1].text, "hello");
        crate::agent::dialog::close(&mut model);
        assert!(!model.agent.dialog_open());
        crate::agent::panel::toggle_panel(&mut model);
        crate::agent::panel::toggle_panel(&mut model);
        assert_eq!(
            model.tools.visibility,
            crate::data_object::Visibility::Hidden
        );
        assert!(model.agent.session().is_running());

        resume.notify_one();
        manager.update(&mut model, receive(&mut receiver).await);
        manager.update(&mut model, receive(&mut receiver).await);

        assert_eq!(model.agent.session().messages()[1].text, "hello world");
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
    }
}
