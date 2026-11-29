use std::sync::Mutex;

use eggplant_agent::{AgentError, AgentEvent, AgentEventSink, AgentProvider, AgentStreamFuture};
use eggplant_agent_storage::{CompactionRecord, CompactionStore, StoreFuture};

use super::*;

#[derive(Debug, Default)]
struct MemoryCompactions {
    record: Mutex<Option<CompactionRecord>>,
}

impl CompactionStore for MemoryCompactions {
    fn put_compaction<'a>(
        &'a self,
        record: CompactionRecord,
        _cancellation: CancellationToken,
    ) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            *self.record.lock().unwrap() = Some(record);
            Ok(())
        })
    }

    fn latest_compaction<'a>(
        &'a self,
        _session_id: SessionId,
        _cancellation: CancellationToken,
    ) -> StoreFuture<'a, Option<CompactionRecord>> {
        Box::pin(async { Ok(self.record.lock().unwrap().clone()) })
    }
}

#[derive(Debug)]
struct SummaryProvider {
    fail: bool,
}

impl AgentProvider for SummaryProvider {
    fn stream<'a>(
        &'a self,
        _request: eggplant_agent::AgentRequest,
        mut on_event: AgentEventSink<'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async move {
            if self.fail {
                return Err(AgentError::transport("summary failed"));
            }
            on_event(AgentEvent::TextDelta("summary".to_string()));
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }
}

#[derive(Debug, Default)]
struct RecordingSummaryProvider {
    prompts: Mutex<Vec<String>>,
}

impl AgentProvider for RecordingSummaryProvider {
    fn stream<'a>(
        &'a self,
        request: eggplant_agent::AgentRequest,
        mut on_event: AgentEventSink<'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async move {
            self.prompts.lock().unwrap().push(request.prompt);
            on_event(AgentEvent::TextDelta("summary".to_string()));
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }
}

fn runtime(provider: SummaryProvider) -> AgentRuntime {
    let mut runtime = AgentRuntime::default();
    runtime.set_provider(Arc::new(provider));
    runtime
}

fn add_turn(runtime: &mut AgentRuntime, text: &str) {
    let run = runtime.begin(text.to_string(), None, 0).unwrap().id;
    runtime.session_mut().append_delta(run, "answer");
    runtime.session_mut().complete(run);
}

fn settings() -> CompactionSettings {
    CompactionSettings {
        enabled: true,
        reserve_tokens: 0,
        keep_recent_tokens: 4,
    }
}

#[test]
fn prepared_compaction_keeps_running_state_until_completion() {
    let mut runtime = runtime(SummaryProvider { fail: false });
    add_turn(&mut runtime, "first");
    add_turn(&mut runtime, "second");

    let prepared = runtime
        .prepare_compaction(CompactionReason::Manual, settings())
        .unwrap()
        .unwrap();
    assert!(runtime.is_compacting());
    drop(prepared);
    assert!(runtime.is_compacting());
}

#[tokio::test]
async fn repeated_compaction_supplies_the_previous_summary_and_preserves_raw_turns() {
    let provider = Arc::new(RecordingSummaryProvider::default());
    let mut runtime = AgentRuntime::default();
    runtime.set_provider(provider.clone());
    add_turn(&mut runtime, "first");
    add_turn(&mut runtime, "second");
    runtime
        .compact(CompactionReason::Manual, settings(), 0)
        .await
        .unwrap();
    add_turn(&mut runtime, "third");

    runtime
        .compact(CompactionReason::Manual, settings(), 1)
        .await
        .unwrap();

    assert_eq!(runtime.session().messages().len(), 6);
    let prompts = provider.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("<previous-summary>\nsummary\n</previous-summary>"));
    assert!(prompts[1].contains("[User]: second"));
    assert!(!prompts[1].contains("[User]: first"));
    let history = runtime.provider_history();
    assert!(history[0].content.contains("summary"));
    assert!(history.iter().any(|message| message.content == "third"));
}

#[tokio::test]
async fn compaction_projects_summary_and_retained_history_without_deleting_raw_turns() {
    let mut runtime = runtime(SummaryProvider { fail: false });
    add_turn(&mut runtime, "first");
    add_turn(&mut runtime, "second");

    let outcome = runtime
        .compact(CompactionReason::Manual, settings(), 0)
        .await
        .unwrap();

    assert!(matches!(outcome, CompactionOutcome::Applied(_)));
    assert!(!runtime.is_compacting());
    assert_eq!(runtime.session().messages().len(), 4);
    let history = runtime.provider_history();
    assert_eq!(history[0].role, eggplant_agent::ProviderMessageRole::System);
    assert!(history[0].content.contains("summary"));
    assert!(history.iter().any(|message| message.content == "second"));
    assert!(!history.iter().any(|message| message.content == "first"));
    assert!(runtime.last_context_projection().is_some());

    let snapshot = SessionSnapshot {
        id: runtime.session().id().clone(),
        run: runtime.session().run().cloned(),
        messages: runtime.session().messages().to_vec(),
        tool_events: runtime.session().tool_events().to_vec(),
        compaction: runtime.session().compaction().cloned(),
    };
    let mut restored = AgentRuntime::default();
    restored.restore_session(snapshot, 0, None).unwrap();
    assert_eq!(restored.provider_history(), history);
}

#[tokio::test]
async fn applied_compaction_is_written_through_the_injected_port() {
    let store = Arc::new(MemoryCompactions::default());
    let mut runtime = runtime(SummaryProvider { fail: false });
    runtime.set_compaction_store(store.clone());
    add_turn(&mut runtime, "first");
    add_turn(&mut runtime, "second");

    runtime
        .compact(CompactionReason::Manual, settings(), 42)
        .await
        .unwrap();

    let record = store.record.lock().unwrap().clone().unwrap();
    assert_eq!(record.created_at, 42);
    assert_eq!(record.summary.text, "summary");
}

#[tokio::test]
async fn failed_summary_preserves_the_original_projection() {
    let mut runtime = runtime(SummaryProvider { fail: true });
    add_turn(&mut runtime, "first");
    add_turn(&mut runtime, "second");
    let before = runtime.provider_history();

    let error = runtime
        .compact(CompactionReason::Manual, settings(), 0)
        .await
        .unwrap_err();

    assert_eq!(
        error,
        SummaryError::Provider(AgentError::transport("summary failed"))
    );
    assert!(!runtime.is_compacting());
    assert!(runtime.session().compaction().is_none());
    assert_eq!(runtime.provider_history(), before);
}
