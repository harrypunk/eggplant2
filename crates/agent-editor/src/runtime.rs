use std::sync::Arc;

mod compaction;

pub use compaction::{CompactionOutcome, PreparedCompaction};

use eggplant_agent::{
    AgentContinuation, AgentEvent, AgentProvider, AgentSession, CancellationToken, ContextCapacity,
    ContextProjection, ConversationContextPolicy, ConversationTurn, FullContext, MessageRole,
    ProviderMessage, RequestContext, RetryExecutor, RetryPolicy, RetryWaitFuture, RetryWaitOutcome,
    RetryWaiter, RunId, SessionId, SessionRestoreError, SessionSnapshot, ThinkingId,
    ThinkingOption, ToolCall,
};
use eggplant_agent_storage::{CompactionStore, SessionStore};

use super::EditorContext;

#[derive(Debug)]
struct AgentRunState {
    id: RunId,
    started_at: i64,
    editor_context: Option<EditorContext>,
    cancellation: CancellationToken,
    suspension: Option<AgentContinuation>,
}

impl AgentRunState {
    fn new(id: RunId, started_at: i64, editor_context: Option<EditorContext>) -> Self {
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

    fn started_at(&self, run_id: RunId) -> Option<i64> {
        self.matches(run_id).then_some(self.started_at)
    }

    fn editor_context(&self, run_id: RunId) -> Option<&EditorContext> {
        self.matches(run_id)
            .then_some(self.editor_context.as_ref())
            .flatten()
    }

    fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    fn cancel(&self) {
        self.cancellation.cancel();
    }

    fn suspend(&mut self, run_id: RunId, continuation: AgentContinuation) {
        if self.matches(run_id) {
            self.suspension = Some(continuation);
        }
    }

    fn take_suspension(&mut self, run_id: RunId) -> Option<AgentContinuation> {
        self.matches(run_id)
            .then_some(self.suspension.take())
            .flatten()
    }

    fn clear_suspension(&mut self) {
        self.suspension = None;
    }
}

#[derive(Debug)]
enum CompactionState {
    Idle,
    Running { cancellation: CancellationToken },
}

/// Runtime state and lifecycle operations independent of Agent presentation.
#[derive(Debug)]
pub struct AgentRuntime {
    session: AgentSession,
    provider: Option<Arc<dyn AgentProvider>>,
    run: Option<AgentRunState>,
    store: Option<Arc<dyn SessionStore>>,
    compaction_store: Option<Arc<dyn CompactionStore>>,
    context_policy: Arc<dyn ConversationContextPolicy>,
    last_context: Option<ContextProjection>,
    storage_error: Option<String>,
    session_created_at: Option<i64>,
    session_title: Option<String>,
    session_revision: u64,
    compaction: CompactionState,
    provider_name: String,
    model: Option<String>,
    thinking_id: Option<ThinkingId>,
    retry: Arc<RetryExecutor>,
}

impl Default for AgentRuntime {
    fn default() -> Self {
        Self {
            session: AgentSession::default(),
            provider: None,
            run: None,
            store: None,
            compaction_store: None,
            context_policy: Arc::new(FullContext),
            last_context: None,
            storage_error: None,
            session_created_at: None,
            session_title: None,
            session_revision: 0,
            compaction: CompactionState::Idle,
            provider_name: "fake".to_string(),
            model: None,
            thinking_id: None,
            retry: Arc::new(RetryExecutor::new(
                RetryPolicy {
                    enabled: false,
                    ..RetryPolicy::default()
                },
                Arc::new(ImmediateWaiter),
            )),
        }
    }
}

#[derive(Debug)]
struct ImmediateWaiter;

impl RetryWaiter for ImmediateWaiter {
    fn wait(
        &self,
        _delay: std::time::Duration,
        _cancellation: CancellationToken,
    ) -> RetryWaitFuture<'_> {
        Box::pin(async { RetryWaitOutcome::Elapsed })
    }
}

/// Semantic result of reducing one provider event.
pub enum AgentApplyOutcome {
    None,
    MainThreadToolRequested(ToolCall),
    ContinuationRequested,
}

/// Runtime outcome emitted after a session run starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunStarted {
    pub id: RunId,
    pub started_at: i64,
}

/// Semantic result of replacing a finalized session without presentation side effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRestored {
    pub session_id: SessionId,
    pub last_run_id: Option<RunId>,
}

/// Semantic result of starting a clean session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionReset {
    pub session_id: SessionId,
}

impl AgentRuntime {
    /// Begin one session run without producing presentation side effects.
    pub fn begin(
        &mut self,
        prompt: String,
        context: Option<EditorContext>,
        now: i64,
    ) -> Option<RunStarted> {
        if prompt.trim().is_empty() {
            return None;
        }
        let title = self.session_title.is_none().then(|| title_text(&prompt));
        let run_id = self.session.begin(prompt)?;
        self.session_created_at.get_or_insert(now);
        self.advance_session_revision();
        if let Some(title) = title {
            self.session_title = Some(title);
        }
        self.run = Some(AgentRunState::new(run_id, now, context));
        Some(RunStarted {
            id: run_id,
            started_at: now,
        })
    }

    pub fn new_session(&mut self) -> Option<SessionReset> {
        match self.session.is_running() {
            true => None,
            false => {
                let session = AgentSession::default();
                let reset = SessionReset {
                    session_id: session.id().clone(),
                };
                self.session = session;
                self.run = None;
                self.session_created_at = None;
                self.session_title = None;
                self.storage_error = None;
                self.last_context = None;
                self.advance_session_revision();
                Some(reset)
            }
        }
    }

    pub fn begin_session_restore(&mut self) -> Result<u64, SessionRestoreError> {
        match self.session.is_running() {
            true => Err(SessionRestoreError::RunInProgress),
            false => Ok(self.advance_session_revision()),
        }
    }

    pub fn is_current_session_revision(&self, revision: u64) -> bool {
        self.session_revision == revision
    }

    pub fn restore_session(
        &mut self,
        snapshot: SessionSnapshot,
        created_at: i64,
        title: Option<String>,
    ) -> Result<SessionRestored, SessionRestoreError> {
        if self.session.is_running() {
            return Err(SessionRestoreError::RunInProgress);
        }
        let session = AgentSession::restore(snapshot)?;
        let title = title.or_else(|| {
            session
                .messages()
                .iter()
                .find(|message| message.role == MessageRole::User)
                .map(|message| title_text(&message.text))
        });
        let restored = SessionRestored {
            session_id: session.id().clone(),
            last_run_id: session.run().map(|run| run.id),
        };
        self.session = session;
        self.run = None;
        self.session_created_at = Some(created_at);
        self.session_title = title;
        self.storage_error = None;
        self.last_context = None;
        self.advance_session_revision();
        Ok(restored)
    }

    pub fn apply_event(&mut self, run_id: RunId, event: AgentEvent) -> AgentApplyOutcome {
        if !matches!(&event, AgentEvent::RetryScheduled(_)) {
            self.session.clear_retry();
        }
        match event {
            AgentEvent::TextDelta(delta) => {
                self.session.append_delta(run_id, &delta);
                AgentApplyOutcome::None
            }
            AgentEvent::ThinkingDelta(delta) => {
                self.session.append_thinking_delta(run_id, &delta);
                AgentApplyOutcome::None
            }
            AgentEvent::Usage(usage) => {
                self.session.record_usage(run_id, usage);
                AgentApplyOutcome::None
            }
            AgentEvent::RetryScheduled(schedule) => {
                self.session.schedule_retry(run_id, schedule);
                AgentApplyOutcome::None
            }
            AgentEvent::AttemptFailed(error) => {
                self.session.fail_attempt(run_id, error.into_message());
                AgentApplyOutcome::None
            }
            AgentEvent::Complete => {
                self.session.complete(run_id);
                AgentApplyOutcome::None
            }
            AgentEvent::ToolCalls(calls) => {
                calls.into_iter().for_each(|call| {
                    self.session.record_tool_call(run_id, &call);
                });
                AgentApplyOutcome::None
            }
            AgentEvent::ToolExecutionStarted { call_id } => {
                self.session.start_tool_call(run_id, &call_id);
                AgentApplyOutcome::None
            }
            AgentEvent::ToolResults(results) => {
                results.into_iter().for_each(|result| {
                    self.session.complete_tool_call(run_id, result);
                });
                AgentApplyOutcome::None
            }
            AgentEvent::MainThreadToolRequested { call, continuation } => {
                match self.session.tool_call_is_pending(run_id, &call.id) {
                    true => {
                        self.suspend(run_id, continuation);
                        AgentApplyOutcome::MainThreadToolRequested(call)
                    }
                    false => AgentApplyOutcome::None,
                }
            }
            AgentEvent::ContinuationReady { continuation } => {
                match self.run.as_ref().is_some_and(|run| run.matches(run_id)) {
                    true => {
                        self.suspend(run_id, continuation);
                        AgentApplyOutcome::ContinuationRequested
                    }
                    false => AgentApplyOutcome::None,
                }
            }
            AgentEvent::Failed(error) => {
                self.session.fail(run_id, error);
                AgentApplyOutcome::None
            }
        }
    }

    pub fn session(&self) -> &AgentSession {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut AgentSession {
        &mut self.session
    }

    pub fn provider_history(&self) -> Vec<ProviderMessage> {
        self.context_projection_for("").history
    }

    pub fn context_projection(&self) -> ContextProjection {
        self.context_projection_for("")
    }

    pub fn context_projection_for(&self, prompt: &str) -> ContextProjection {
        let turns = self.session.compacted_turns();
        let compacted_history = self
            .session
            .compaction()
            .map(|_| self.session.provider_history());
        self.with_request_context(&turns, prompt, |request| {
            let request = compacted_history
                .as_deref()
                .map_or(request, |history| request.with_follow_up(history));
            self.context_policy.project_request(request)
        })
    }

    fn with_request_context<T>(
        &self,
        turns: &[ConversationTurn],
        prompt: &str,
        operation: impl FnOnce(RequestContext<'_>) -> T,
    ) -> T {
        let request = RequestContext::new(turns, prompt);
        let request = self
            .provider
            .as_ref()
            .and_then(|provider| provider.context_window())
            .map_or(request, |capacity| {
                request.with_capacity(ContextCapacity::new(capacity))
            });
        let request = self
            .session
            .latest_usage()
            .map_or(request, |usage| request.with_measured_usage(usage));
        let request = self
            .session
            .latest_usage_run()
            .map_or(request, |run_id| request.with_usage_run(run_id));
        let request = self
            .provider
            .as_ref()
            .and_then(|provider| provider.token_estimator())
            .map_or(request, |estimator| request.with_estimator(estimator));
        operation(request)
    }

    pub fn retry_executor(&self) -> Arc<RetryExecutor> {
        self.retry.clone()
    }

    pub fn set_retry_executor(&mut self, retry: Arc<RetryExecutor>) {
        self.retry = retry;
    }

    pub fn set_context_policy(&mut self, policy: Arc<dyn ConversationContextPolicy>) {
        self.context_policy = policy;
        self.last_context = None;
    }

    pub fn record_context_projection(&mut self, projection: ContextProjection) {
        self.last_context = Some(projection);
    }

    pub fn last_context_projection(&self) -> Option<&ContextProjection> {
        self.last_context.as_ref()
    }

    pub fn set_provider(&mut self, provider: Arc<dyn AgentProvider>) {
        self.provider_name = "custom".to_string();
        self.provider = Some(provider);
        self.last_context = None;
    }

    pub fn set_provider_metadata(&mut self, name: String, model: Option<String>) {
        self.provider_name = name;
        self.model = model;
    }

    pub fn clear_provider(&mut self) {
        self.provider = None;
        self.provider_name = "fake".to_string();
        self.model = None;
        self.last_context = None;
    }

    pub fn provider(&self) -> Option<Arc<dyn AgentProvider>> {
        self.provider.clone()
    }

    pub fn provider_name(&self) -> &str {
        &self.provider_name
    }

    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    pub fn thinking_id(&self) -> Option<ThinkingId> {
        self.thinking_id.clone()
    }

    pub fn set_thinking_id(&mut self, id: ThinkingId) {
        self.thinking_id = Some(id);
    }

    pub fn thinking_options(&self) -> &[ThinkingOption] {
        self.provider
            .as_ref()
            .map_or(&[], |provider| provider.thinking_options())
    }

    pub fn set_session_store(&mut self, store: Arc<dyn SessionStore>) {
        self.store = Some(store);
    }

    pub fn set_compaction_store(&mut self, store: Arc<dyn CompactionStore>) {
        self.compaction_store = Some(store);
    }

    pub fn session_store(&self) -> Option<Arc<dyn SessionStore>> {
        self.store.clone()
    }

    pub fn compaction_store(&self) -> Option<Arc<dyn CompactionStore>> {
        self.compaction_store.clone()
    }

    pub fn storage_error(&self) -> Option<&str> {
        self.storage_error.as_deref()
    }

    pub fn report_storage_error(&mut self, error: String) {
        self.storage_error = Some(error);
    }

    pub fn session_created_at(&self) -> Option<i64> {
        self.session_created_at
    }

    pub fn session_title(&self) -> Option<&str> {
        self.session_title.as_deref()
    }

    pub fn run_started_at(&self, run_id: RunId) -> Option<i64> {
        self.run.as_ref().and_then(|run| run.started_at(run_id))
    }

    pub fn run_context(&self, run_id: RunId) -> Option<&EditorContext> {
        self.run.as_ref().and_then(|run| run.editor_context(run_id))
    }

    pub fn complete_storage(
        &mut self,
        session_id: &SessionId,
        run_id: RunId,
        result: Result<(), String>,
    ) -> Option<String> {
        let current = self.session.id() == session_id
            && self.session.run().is_some_and(|run| run.id == run_id);
        if !current {
            return None;
        }
        self.storage_error = result.err();
        self.storage_error.clone()
    }

    fn advance_session_revision(&mut self) -> u64 {
        self.session_revision = self.session_revision.wrapping_add(1);
        self.session_revision
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.run
            .as_ref()
            .map(|run| run.cancellation())
            .unwrap_or_default()
    }

    pub fn begin_cancellation(&mut self) -> CancellationToken {
        self.run
            .as_ref()
            .map(|run| run.cancellation())
            .unwrap_or_default()
    }

    pub fn cancel_active(&self) {
        if let Some(run) = &self.run {
            run.cancel();
        }
    }

    pub fn suspend(&mut self, run_id: RunId, continuation: AgentContinuation) {
        if let Some(run) = &mut self.run {
            run.suspend(run_id, continuation);
        }
    }

    pub fn take_suspension(&mut self, run_id: RunId) -> Option<AgentContinuation> {
        self.run
            .as_mut()
            .and_then(|run| run.take_suspension(run_id))
    }

    pub fn clear_suspension(&mut self) {
        if let Some(run) = &mut self.run {
            run.clear_suspension();
        }
    }
}

fn title_text(text: &str) -> String {
    text.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_begin_has_no_presentation_requirements() {
        let mut runtime = AgentRuntime::default();
        assert!(runtime.begin("".to_string(), None, 1).is_none());

        let first = runtime.begin("hello".to_string(), None, 123).unwrap();
        assert_eq!(runtime.session_created_at(), Some(123));
        assert_eq!(runtime.session_title(), Some("hello"));
        assert!(runtime.session().is_running());
        assert_eq!(runtime.session().run().unwrap().id, first.id);
    }

    #[test]
    fn injected_context_policy_projects_history_without_presentation_state() {
        let mut runtime = AgentRuntime::default();
        let first = runtime.begin("first".to_string(), None, 10).unwrap().id;
        runtime.session_mut().append_delta(first, "first answer");
        runtime.session_mut().complete(first);
        let second = runtime.begin("second".to_string(), None, 20).unwrap().id;
        runtime.session_mut().append_delta(second, "second answer");
        runtime.session_mut().complete(second);
        runtime.set_context_policy(Arc::new(eggplant_agent::BoundedContext::new(1, usize::MAX)));

        let projection = runtime.context_projection();

        assert_eq!(projection.omitted_turns, 1);
        assert_eq!(
            projection.history,
            vec![
                ProviderMessage::user("second".to_string()),
                ProviderMessage::assistant("second answer".to_string(), Vec::new()),
            ]
        );
    }

    #[test]
    fn provider_capacity_and_estimator_are_part_of_request_projection() {
        #[derive(Debug)]
        struct CapacityProvider;

        impl AgentProvider for CapacityProvider {
            fn context_window(&self) -> Option<u64> {
                Some(13)
            }

            fn token_estimator(&self) -> Option<&dyn eggplant_agent::TokenEstimator> {
                Some(self)
            }

            fn stream<'a>(
                &'a self,
                _request: eggplant_agent::AgentRequest,
                _on_event: eggplant_agent::AgentEventSink<'a>,
            ) -> eggplant_agent::AgentStreamFuture<'a> {
                Box::pin(async { Ok(()) })
            }
        }

        impl eggplant_agent::TokenEstimator for CapacityProvider {
            fn estimate(&self, input: eggplant_agent::TokenInput<'_>) -> Option<u64> {
                let history = input
                    .turns
                    .iter()
                    .map(|turn| turn.user.len() + turn.answer.len())
                    .sum::<usize>();
                Some((history + input.prompt.len()) as u64)
            }
        }

        let mut runtime = AgentRuntime::default();
        let first = runtime
            .begin("a much older and longer question".to_string(), None, 10)
            .unwrap()
            .id;
        runtime
            .session_mut()
            .append_delta(first, "an equally long answer");
        runtime.session_mut().complete(first);
        let second = runtime.begin("keep".to_string(), None, 20).unwrap().id;
        runtime.session_mut().append_delta(second, "latest");
        runtime.session_mut().complete(second);
        runtime.set_provider(Arc::new(CapacityProvider));
        runtime.set_context_policy(Arc::new(eggplant_agent::BoundedContext::new(
            10,
            usize::MAX,
        )));

        let projection = runtime.context_projection_for("new");

        assert_eq!(projection.omitted_turns, 1);
        assert_eq!(projection.measurement.capacity_tokens, Some(13));
        assert_eq!(projection.measurement.estimated_input_tokens, Some(13));
        assert_eq!(projection.measurement.fits_capacity, Some(true));
        assert_eq!(
            projection.history,
            vec![
                ProviderMessage::user("keep".to_string()),
                ProviderMessage::assistant("latest".to_string(), Vec::new()),
            ]
        );
        runtime.record_context_projection(projection.clone());
        assert_eq!(runtime.last_context_projection(), Some(&projection));
        runtime.set_context_policy(Arc::new(FullContext));
        assert!(runtime.last_context_projection().is_none());
    }

    #[test]
    fn new_session_resets_only_finalized_conversation_state() {
        let mut runtime = AgentRuntime::default();
        let previous_session = runtime.session().id().clone();
        let first = runtime.begin("first".to_string(), None, 10).unwrap().id;
        runtime.session_mut().complete(first);

        let reset = runtime.new_session().unwrap();
        assert_ne!(reset.session_id, previous_session);
        assert_eq!(runtime.session().id(), &reset.session_id);
        assert!(runtime.session().messages().is_empty());
        assert!(runtime.session().run().is_none());
        assert_eq!(runtime.session_created_at(), None);
        assert_eq!(runtime.session_title(), None);

        runtime.begin("active".to_string(), None, 20).unwrap();
        assert_eq!(runtime.new_session(), None);
        assert!(runtime.session().is_running());
    }

    #[test]
    fn retry_schedule_is_run_scoped_and_cleared_by_the_next_event() {
        let mut runtime = AgentRuntime::default();
        let run = runtime.begin("question".to_string(), None, 1).unwrap().id;
        let schedule = eggplant_agent::RetrySchedule {
            attempt: 1,
            max_retries: 3,
            delay: std::time::Duration::from_secs(2),
        };
        runtime.apply_event(run, AgentEvent::RetryScheduled(schedule));
        assert_eq!(runtime.session().retry_schedule(), Some(schedule));
        let newer = eggplant_agent::RetrySchedule {
            attempt: 2,
            ..schedule
        };
        runtime.apply_event(run, AgentEvent::RetryScheduled(newer));
        assert_eq!(runtime.session().retry_schedule(), Some(newer));

        runtime.apply_event(run, AgentEvent::TextDelta("answer".to_string()));

        assert_eq!(runtime.session().retry_schedule(), None);
    }

    #[test]
    fn restore_does_not_replace_an_active_session() {
        let mut runtime = AgentRuntime::default();
        let session_id = runtime.session().id().clone();
        let active = runtime.begin("active".to_string(), None, 10).unwrap().id;
        let snapshot = SessionSnapshot {
            id: SessionId::from("stored"),
            run: Some(eggplant_agent::AgentRun {
                id: RunId(9),
                status: eggplant_agent::RunStatus::Complete,
            }),
            messages: Vec::new(),
            tool_events: Vec::new(),
            compaction: None,
        };

        assert_eq!(
            runtime.restore_session(snapshot, 1, None),
            Err(SessionRestoreError::RunInProgress)
        );
        assert_eq!(runtime.session().id(), &session_id);
        assert_eq!(runtime.session().run().unwrap().id, active);
        assert!(runtime.session().is_running());
    }
}
