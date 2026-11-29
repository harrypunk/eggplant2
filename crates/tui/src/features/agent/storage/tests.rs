use super::*;

fn ready(runtime: &AgentRuntime, now: i64) -> FinalizedRun {
    match finalized_run(runtime, None, now) {
        Finalization::Ready(run) => *run,
        Finalization::NotFinalized => panic!("run should be finalized"),
        Finalization::Invalid(error) => panic!("finalization failed: {error}"),
    }
}

#[test]
fn finalized_record_uses_runtime_timestamps_without_ui_state() {
    let mut runtime = AgentRuntime::default();
    let run = runtime.begin("question".to_string(), None, 10).unwrap().id;
    runtime.session_mut().complete(run);
    let created = runtime.session_created_at();
    let started = runtime.run_started_at(run);

    let record = ready(&runtime, 123);

    assert_eq!(record.session.created_at, created.unwrap());
    assert_eq!(record.run.created_at, started.unwrap());
    assert_eq!(record.run.completed_at, Some(123));
    assert_eq!(runtime.session_created_at(), created);
    assert_eq!(runtime.run_started_at(run), started);
}

#[test]
fn running_run_is_not_finalized() {
    let mut runtime = AgentRuntime::default();
    runtime.begin("question".to_string(), None, 10).unwrap();

    assert!(matches!(
        finalized_run(&runtime, None, 20),
        Finalization::NotFinalized
    ));
}

#[test]
fn missing_run_metadata_is_an_explicit_invalid_outcome() {
    let mut runtime = AgentRuntime::default();
    runtime
        .restore_session(
            SessionSnapshot {
                id: SessionId::from("stored"),
                run: Some(AgentRun {
                    id: RunId(4),
                    status: eggplant_agent::RunStatus::Complete,
                }),
                messages: Vec::new(),
                tool_events: Vec::new(),
                compaction: None,
            },
            10,
            None,
        )
        .unwrap();

    assert!(matches!(
        finalized_run(&runtime, None, 20),
        Finalization::Invalid(FinalizationError::MissingRunStartedAt(RunId(4)))
    ));
}

#[test]
fn finalized_record_projects_only_the_current_run() {
    let mut runtime = AgentRuntime::default();
    runtime.set_provider_metadata("test".to_string(), Some("model".to_string()));
    let first = runtime
        .begin("first question".to_string(), None, 10)
        .unwrap()
        .id;
    runtime.session_mut().append_delta(first, "first answer");
    runtime.session_mut().complete(first);
    let second = runtime
        .begin("second question".to_string(), None, 30)
        .unwrap()
        .id;
    runtime.session_mut().append_delta(second, "second answer");
    let call = eggplant_agent::ToolCall {
        id: "read-1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    };
    runtime.session_mut().record_tool_call(second, &call);
    runtime.session_mut().complete_tool_call(
        second,
        eggplant_agent::ToolResult {
            call_id: call.id,
            status: eggplant_agent::ToolResultStatus::Success,
            content: "contents".to_string(),
            truncated: false,
        },
    );
    runtime.session_mut().complete(second);

    let record = ready(&runtime, 40);

    assert_eq!(record.run.id, second);
    assert_eq!(record.run.provider, "test");
    assert_eq!(record.run.model.as_deref(), Some("model"));
    assert_eq!(record.session.title.as_deref(), Some("first question"));
    assert_eq!(
        record
            .messages
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["second question", "second answer"]
    );
    assert_eq!(
        record
            .messages
            .iter()
            .map(|message| (message.sequence, message.created_at))
            .collect::<Vec<_>>(),
        [(0, 30), (1, 40)]
    );
    assert_eq!(record.tool_calls.len(), 1);
    assert_eq!(record.tool_calls[0].run_id, second);
    assert_eq!(record.tool_calls[0].sequence, 0);
    assert_eq!(record.tool_calls[0].created_at, 30);
    assert_eq!(record.tool_calls[0].completed_at, Some(40));
}

#[test]
fn title_does_not_follow_bounded_transcript_eviction() {
    let mut runtime = AgentRuntime::default();
    (0..51).for_each(|index| {
        let prompt = match index {
            0 => "original title".to_string(),
            _ => format!("prompt-{index}"),
        };
        let run = runtime.begin(prompt, None, index).unwrap().id;
        runtime.session_mut().append_delta(run, "answer");
        runtime.session_mut().complete(run);
    });
    assert_ne!(
        runtime
            .session()
            .messages()
            .iter()
            .find(|message| message.role == MessageRole::User)
            .map(|message| message.text.as_str()),
        Some("original title")
    );

    let record = ready(&runtime, 100);

    assert_eq!(record.session.title.as_deref(), Some("original title"));
}

#[test]
fn stored_transcript_rehydrates_through_pages_and_continues_run_ids() {
    let (store, _directory) = crate::test_utils::session_store();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut source = AgentRuntime::default();
            let first = source
                .begin("first question".to_string(), None, 10)
                .unwrap()
                .id;
            source.session_mut().append_delta(first, "first answer");
            let call = eggplant_agent::ToolCall {
                id: "read-1".to_string(),
                name: "read".to_string(),
                arguments: "{}".to_string(),
            };
            source.session_mut().record_tool_call(first, &call);
            source.session_mut().complete_tool_call(
                first,
                eggplant_agent::ToolResult {
                    call_id: call.id,
                    status: eggplant_agent::ToolResultStatus::Success,
                    content: "contents".to_string(),
                    truncated: false,
                },
            );
            source.session_mut().complete(first);
            store
                .finalize_run(ready(&source, 20), CancellationToken::default())
                .await
                .unwrap();
            let second = source
                .begin("second question".to_string(), None, 30)
                .unwrap()
                .id;
            source.session_mut().append_delta(second, "second answer");
            source.session_mut().complete(second);
            store
                .finalize_run(ready(&source, 40), CancellationToken::default())
                .await
                .unwrap();

            let session_id = source.session().id().clone();
            let LoadedSession {
                snapshot,
                created_at,
                title,
            } = load_session_page(
                store.as_ref(),
                session_id.clone(),
                CancellationToken::default(),
                1,
            )
            .await
            .unwrap();
            let mut restored = AgentRuntime::default();
            let outcome = restored
                .restore_session(snapshot, created_at, title)
                .unwrap();

            assert_eq!(outcome.session_id, session_id);
            assert_eq!(outcome.last_run_id, Some(second));
            assert_eq!(restored.session_created_at(), Some(10));
            assert_eq!(restored.session().messages().len(), 4);
            assert_eq!(restored.session().tool_events().len(), 1);
            let history = restored.provider_history();
            assert_eq!(history.len(), 6);
            assert!(
                history
                    .iter()
                    .any(|message| message.role == eggplant_agent::ProviderMessageRole::Tool)
            );
            assert!(history.iter().any(|message| !message.tool_calls.is_empty()));
            assert_eq!(restored.session_title(), Some("first question"));
            let third = restored
                .begin("third question".to_string(), None, 50)
                .unwrap();
            assert_eq!(third.id, RunId(second.0 + 1));
            assert_eq!(restored.session_title(), Some("first question"));
            assert_eq!(restored.provider_history().len(), 6);
        });
}

#[test]
fn failed_attempt_diagnostics_survive_storage_and_restore() {
    let (store, _directory) = crate::test_utils::session_store();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut source = AgentRuntime::default();
            let run = source
                .begin("fix main.rs".to_string(), None, 10)
                .unwrap()
                .id;
            source.session_mut().append_delta(run, "partial");
            source
                .session_mut()
                .fail_attempt(run, "stream failed".to_string());
            source.session_mut().append_delta(run, "recovered");
            source.session_mut().complete(run);
            let record = ready(&source, 20);
            assert_eq!(record.messages[1].error.as_deref(), Some("stream failed"));
            store
                .finalize_run(record, CancellationToken::default())
                .await
                .unwrap();

            let loaded = load_session(
                store.as_ref(),
                source.session().id().clone(),
                CancellationToken::default(),
            )
            .await
            .unwrap();
            let mut restored = AgentRuntime::default();
            restored
                .restore_session(loaded.snapshot, loaded.created_at, loaded.title)
                .unwrap();

            assert_eq!(restored.session().messages().len(), 3);
            assert_eq!(
                restored.session().messages()[1].error(),
                Some("stream failed")
            );
            assert_eq!(restored.session().messages()[2].text, "recovered");
            assert!(
                restored
                    .provider_history()
                    .iter()
                    .all(|message| !message.content.contains("partial"))
            );
        });
}

#[test]
fn stale_storage_completion_does_not_change_the_newer_run() {
    let mut model = Model::default();
    let session_id = model.agent.session().id().clone();
    let first = model
        .agent
        .session_mut()
        .begin("first".to_string())
        .unwrap();
    model.agent.runtime_mut().complete_storage(
        &session_id,
        first,
        Err("first failure".to_string()),
    );
    model.agent.session_mut().complete(first);
    let second = model
        .agent
        .session_mut()
        .begin("second".to_string())
        .unwrap();

    let effect = Box::new(StorageCompletion {
        session_id,
        run_id: first,
        result: Ok(()),
    })
    .update(&mut model);

    assert!(effect.is_none());
    assert_eq!(model.agent.storage_error(), Some("first failure"));
    assert_eq!(model.agent.session().run().unwrap().id, second);
}
