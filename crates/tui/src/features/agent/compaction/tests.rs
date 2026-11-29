use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use eggplant_agent::{
    AgentError, AgentEvent, AgentEventSink, AgentProvider, AgentRequest, AgentStreamFuture,
    ProviderMessageRole, RunStatus,
};
use eggplant_agent_storage::{StorageError, StoreFuture};

use super::*;
use crate::manager::message_manager::MessageManager;

#[derive(Debug)]
struct SummaryProvider;

impl AgentProvider for SummaryProvider {
    fn stream<'a>(
        &'a self,
        _request: eggplant_agent::AgentRequest,
        mut on_event: AgentEventSink<'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async move {
            on_event(AgentEvent::TextDelta("summary".to_string()));
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }
}

fn add_turn(model: &mut Model, text: String) {
    let run = model.agent.runtime_mut().begin(text, None, 0).unwrap().id;
    model.agent.session_mut().append_delta(run, "answer");
    model.agent.session_mut().complete(run);
}

fn add_long_turns(model: &mut Model) {
    for text in ["first", "second", "third"] {
        add_turn(model, text.repeat(8_000));
    }
}

#[test]
fn manual_compaction_uses_worker_then_main_thread_completion() {
    let mut model = Model::default();
    model.agent.set_provider(Arc::new(SummaryProvider));
    add_long_turns(&mut model);

    let effect = compact(&mut model).unwrap();
    assert!(model.agent.runtime().is_compacting());
    let Effect::Feature(effect) = effect else {
        panic!("expected compaction work");
    };
    let message = effect.perform();
    MessageManager::default().update(&mut model, message);

    assert!(!model.agent.runtime().is_compacting());
    let history = model.agent.runtime().provider_history();
    assert_eq!(history[0].role, ProviderMessageRole::System);
    assert!(history[0].content.contains("summary"));
    assert!(history.iter().any(|message| {
        message.role == ProviderMessageRole::User && message.content.starts_with("third")
    }));
}

#[test]
fn cancelling_prepared_compaction_does_not_apply_a_summary() {
    let mut model = Model::default();
    model.agent.set_provider(Arc::new(SummaryProvider));
    add_long_turns(&mut model);

    let effect = compact(&mut model).unwrap();
    assert!(model.agent.runtime().cancel_compaction());
    let Effect::Feature(effect) = effect else {
        panic!("expected compaction work");
    };
    let message = effect.perform();
    MessageManager::default().update(&mut model, message);

    assert!(!model.agent.runtime().is_compacting());
    assert!(model.agent.session().compaction().is_none());
}

#[derive(Debug)]
struct AutomaticProvider {
    capacity: Arc<AtomicU64>,
    requests: Arc<Mutex<Vec<AgentRequest>>>,
    fail_summary: bool,
    tools: bool,
}

impl AgentProvider for AutomaticProvider {
    fn stream<'a>(
        &'a self,
        request: AgentRequest,
        mut on_event: AgentEventSink<'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async move {
            if !request.allow_tools {
                if self.fail_summary {
                    return Err(AgentError::transport("summary failed"));
                }
                on_event(AgentEvent::TextDelta("automatic summary".to_string()));
                on_event(AgentEvent::Complete);
                return Ok(());
            }
            self.requests.lock().unwrap().push(request.clone());
            if self.tools && !request.prompt.is_empty() {
                self.capacity.store(100, Ordering::Relaxed);
                on_event(AgentEvent::ToolCalls(vec![eggplant_agent::ToolCall {
                    id: "read-1".to_string(),
                    name: "read".to_string(),
                    arguments: r#"{"path":"main.rs"}"#.to_string(),
                }]));
            } else {
                on_event(AgentEvent::TextDelta("done".to_string()));
            }
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }

    fn context_window(&self) -> Option<u64> {
        Some(self.capacity.load(Ordering::Relaxed))
    }
}

fn automatic_provider(
    capacity: u64,
    tools: bool,
    fail_summary: bool,
) -> (Arc<AutomaticProvider>, Arc<Mutex<Vec<AgentRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    (
        Arc::new(AutomaticProvider {
            capacity: Arc::new(AtomicU64::new(capacity)),
            requests: requests.clone(),
            fail_summary,
            tools,
        }),
        requests,
    )
}

fn drive(manager: &MessageManager, model: &mut Model, effect: Effect) -> Option<Effect> {
    let Effect::Feature(effect) = effect else {
        panic!("expected feature effect");
    };
    manager.update(model, effect.perform())
}

fn workspace_model(provider: Arc<AutomaticProvider>) -> (tempfile::TempDir, Model) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.rs"), "hello").unwrap();
    let mut model = crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
    model.agent.set_provider(provider);
    super::super::dialog::open(&mut model);
    (directory, model)
}

#[test]
fn threshold_compaction_defers_then_submits_the_preserved_prompt() {
    let (provider, requests) = automatic_provider(100, false, false);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("next");
    let manager = MessageManager::default();

    let effect = super::super::work::submit(&mut model).unwrap();
    assert!(model.agent.runtime().is_compacting());
    assert_eq!(model.agent.prompt(), "next");
    let provider_run = drive(&manager, &mut model, effect).unwrap();
    assert!(!model.agent.runtime().is_compacting());
    drive(&manager, &mut model, provider_run);

    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Complete
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].prompt, "next");
    assert!(requests[0].history[0].content.contains("automatic summary"));
    assert!(
        requests[0]
            .history
            .iter()
            .any(|message| message.content.starts_with("third"))
    );
    assert!(
        !requests[0]
            .history
            .iter()
            .any(|message| message.content.starts_with("first"))
    );
}

#[test]
fn failed_threshold_summary_preserves_the_prompt_and_does_not_start_a_run() {
    let (provider, requests) = automatic_provider(100, false, true);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    let previous_run = model.agent.session().run().unwrap().id;
    model.agent.set_prompt("next");
    let manager = MessageManager::default();

    let effect = super::super::work::submit(&mut model).unwrap();
    drive(&manager, &mut model, effect);

    assert_eq!(model.agent.session().run().unwrap().id, previous_run);
    assert_eq!(model.agent.prompt(), "next");
    assert!(model.agent.session().compaction().is_none());
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn a_second_submission_is_rejected_while_the_first_is_compacting() {
    let (provider, requests) = automatic_provider(100, false, false);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("next");

    let pending = super::super::work::submit(&mut model).unwrap();
    let rejection = super::super::work::submit(&mut model).unwrap();

    assert!(model.agent.runtime().is_compacting());
    assert_eq!(model.agent.prompt(), "next");
    assert!(requests.lock().unwrap().is_empty());
    drop((pending, rejection));
}

#[test]
fn post_tool_compaction_rebases_only_earlier_history_before_resuming() {
    let (provider, requests) = automatic_provider(u64::MAX, true, false);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("read main.rs");
    let manager = MessageManager::default();

    let first_round = super::super::work::submit(&mut model).unwrap();
    assert!(!model.agent.runtime().is_compacting());
    let compact = drive(&manager, &mut model, first_round).unwrap();
    assert!(model.agent.runtime().is_compacting());
    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Streaming
    );
    let resumed = drive(&manager, &mut model, compact).unwrap();
    drive(&manager, &mut model, resumed);

    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Complete
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let history = &requests[1].history;
    assert!(history[0].content.contains("automatic summary"));
    assert!(
        history
            .iter()
            .any(|message| message.content.starts_with("third"))
    );
    assert!(
        !history
            .iter()
            .any(|message| message.content.starts_with("first"))
    );
    assert!(
        history
            .iter()
            .any(|message| message.content == "read main.rs")
    );
    assert!(
        history
            .iter()
            .any(|message| message.role == ProviderMessageRole::Tool)
    );
}

#[test]
fn cancelled_post_tool_compaction_cancels_the_run_without_another_provider_round() {
    let (provider, requests) = automatic_provider(u64::MAX, true, false);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("read main.rs");
    let manager = MessageManager::default();

    let first_round = super::super::work::submit(&mut model).unwrap();
    let compact = drive(&manager, &mut model, first_round).unwrap();
    super::super::work::interrupt(&mut model);
    drive(&manager, &mut model, compact);

    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Cancelled
    );
    assert!(model.agent.session().compaction().is_none());
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn stale_completion_does_not_submit_the_deferred_prompt() {
    let (provider, requests) = automatic_provider(100, false, false);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("next");
    let manager = MessageManager::default();

    let pending = super::super::work::submit(&mut model).unwrap();
    model.agent.runtime_mut().new_session().unwrap();
    drive(&manager, &mut model, pending);

    assert!(!model.agent.runtime().is_compacting());
    assert!(model.agent.session().messages().is_empty());
    assert!(model.agent.session().compaction().is_none());
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn failed_post_tool_summary_fails_the_run_without_another_provider_round() {
    let (provider, requests) = automatic_provider(u64::MAX, true, true);
    let (_directory, mut model) = workspace_model(provider);
    add_long_turns(&mut model);
    model.agent.set_prompt("read main.rs");
    let manager = MessageManager::default();

    let first_round = super::super::work::submit(&mut model).unwrap();
    let compact = drive(&manager, &mut model, first_round).unwrap();
    drive(&manager, &mut model, compact);

    assert!(matches!(
        model.agent.session().run().unwrap().status,
        RunStatus::Failed(_)
    ));
    assert!(model.agent.session().compaction().is_none());
    assert_eq!(model.agent.session().tool_events().len(), 1);
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[derive(Debug)]
struct FailingCompactions;

impl CompactionStore for FailingCompactions {
    fn put_compaction<'a>(
        &'a self,
        _record: CompactionRecord,
        _cancellation: eggplant_agent::CancellationToken,
    ) -> StoreFuture<'a, ()> {
        Box::pin(async { Err(StorageError::Backend("write failed".to_string())) })
    }

    fn latest_compaction<'a>(
        &'a self,
        _session_id: eggplant_agent::SessionId,
        _cancellation: eggplant_agent::CancellationToken,
    ) -> StoreFuture<'a, Option<CompactionRecord>> {
        Box::pin(async { Ok(None) })
    }
}

#[test]
fn persistence_failure_does_not_resume_the_suspended_provider_run() {
    let (provider, requests) = automatic_provider(u64::MAX, true, false);
    let (_directory, mut model) = workspace_model(provider);
    model
        .agent
        .runtime_mut()
        .set_compaction_store(Arc::new(FailingCompactions));
    add_long_turns(&mut model);
    model.agent.set_prompt("read main.rs");
    let manager = MessageManager::default();

    let first_round = super::super::work::submit(&mut model).unwrap();
    let compact = drive(&manager, &mut model, first_round).unwrap();
    let persist = drive(&manager, &mut model, compact).unwrap();
    drive(&manager, &mut model, persist);

    assert!(matches!(
        model.agent.session().run().unwrap().status,
        RunStatus::Failed(_)
    ));
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(
        model
            .agent
            .runtime()
            .storage_error()
            .is_some_and(|error| error.contains("write failed"))
    );
}
