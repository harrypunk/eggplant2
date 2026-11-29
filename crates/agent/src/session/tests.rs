use super::*;
use crate::CompactionReason;

#[test]
fn streams_ordered_text_and_rejects_stale_events() {
    let mut session = AgentSession::default();
    let run = session.begin("explain this".to_string()).unwrap();
    assert!(session.append_delta(run, "first"));
    assert!(session.append_delta(run, " second"));
    assert!(session.complete(run));
    assert!(!session.append_delta(run, "late"));

    let messages = session.messages();
    assert_eq!(messages[0].role, MessageRole::User);
    assert_eq!(messages[1].role, MessageRole::Assistant);
    assert_eq!(messages[1].text, "first second");
    assert_eq!(session.run().unwrap().status, RunStatus::Complete);
}

#[test]
fn thinking_and_answer_parts_preserve_order_and_coalesce_adjacent_deltas() {
    let mut session = AgentSession::default();
    let run = session.begin("explain this".to_string()).unwrap();
    assert!(session.append_thinking_delta(run, "plan"));
    assert!(session.append_thinking_delta(run, " more"));
    assert!(session.append_delta(run, "result"));
    assert!(session.append_thinking_delta(run, "check"));
    assert!(session.append_delta(run, "!"));
    assert!(session.complete(run));
    assert!(!session.append_thinking_delta(run, "late"));

    let message = &session.messages()[1];
    assert_eq!(message.text, "result!");
    assert_eq!(
        message.parts(),
        &[
            MessagePart::Thinking("plan more".to_string()),
            MessagePart::Answer("result".to_string()),
            MessagePart::Thinking("check".to_string()),
            MessagePart::Answer("!".to_string()),
        ]
    );
}

#[test]
fn cancel_preserves_partial_text_and_blocks_later_deltas() {
    let mut session = AgentSession::default();
    let run = session.begin("write".to_string()).unwrap();
    session.append_delta(run, "partial");
    assert!(session.cancel());
    assert!(!session.append_delta(run, "ignored"));
    assert!(!session.complete(run));
    assert_eq!(session.run().unwrap().status, RunStatus::Cancelled);
    assert_eq!(session.messages()[1].text, "partial");
}

#[test]
fn empty_prompt_and_concurrent_runs_are_rejected() {
    let mut session = AgentSession::default();
    assert!(session.begin(" ".to_string()).is_none());
    session.begin("one".to_string()).unwrap();
    assert!(session.begin("two".to_string()).is_none());
}

#[test]
fn tool_results_match_their_run_and_survive_cancellation() {
    let mut session = AgentSession::default();
    let first = session.begin("read".to_string()).unwrap();
    let call = ToolCall {
        id: "call-1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    };
    let result = ToolResult {
        call_id: call.id.clone(),
        status: crate::ToolResultStatus::Cancelled,
        content: "cancelled".to_string(),
        truncated: false,
    };
    assert!(session.record_tool_call(first, &call));
    assert!(session.cancel());
    assert!(session.complete_tool_call(first, result.clone()));
    assert_eq!(session.tool_events()[0].result(), Some(&result));

    let second = session.begin("read again".to_string()).unwrap();
    assert_ne!(first, second);
    assert!(!session.complete_tool_call(first, result));
    assert_eq!(session.tool_events().len(), 1);
}

#[test]
fn retry_preserves_failed_attempt_but_projects_only_successful_content() {
    let mut session = AgentSession::default();
    let run = session.begin("fix main.rs".to_string()).unwrap();
    session.append_thinking_delta(run, "first plan");
    session.append_delta(run, "partial");

    assert!(session.fail_attempt(run, "stream failed".to_string()));
    session.append_delta(run, "recovered");
    session.complete(run);

    assert_eq!(session.messages().len(), 3);
    let failed = &session.messages()[1];
    assert_eq!(failed.text, "partial");
    assert_eq!(
        failed.parts(),
        &[
            MessagePart::Thinking("first plan".to_string()),
            MessagePart::Answer("partial".to_string()),
            MessagePart::Error("stream failed".to_string()),
        ]
    );
    assert_eq!(session.messages()[2].text, "recovered");
    assert_eq!(
        session.provider_history(),
        vec![
            ProviderMessage::user("fix main.rs".to_string()),
            ProviderMessage::assistant("recovered".to_string(), Vec::new()),
        ]
    );
    assert!(!session.fail_attempt(run, "stale".to_string()));
}

#[test]
fn pending_tool_identity_is_bound_to_an_active_run_and_call() {
    let mut session = AgentSession::default();
    let run = session.begin("change".to_string()).unwrap();
    let call = ToolCall {
        id: "write-1".to_string(),
        name: "write".to_string(),
        arguments: "{}".to_string(),
    };
    assert!(!session.tool_call_is_pending(run, &call.id));
    assert!(session.record_tool_call(run, &call));
    assert!(session.tool_call_is_pending(run, &call.id));
    assert!(!session.tool_call_is_pending(run, "another-call"));
    assert!(session.cancel());
    assert!(!session.tool_call_is_pending(run, &call.id));
    assert_eq!(session.run().unwrap().status, RunStatus::Cancelled);
}

#[test]
fn tool_execution_state_follows_requested_running_completed_order() {
    let mut session = AgentSession::default();
    let run = session.begin("read".to_string()).unwrap();
    let call = ToolCall {
        id: "call-1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    };
    assert!(session.record_tool_call(run, &call));
    assert_eq!(
        session.tool_events()[0].state(),
        &crate::ToolExecutionState::Requested
    );
    assert!(session.start_tool_call(run, &call.id));
    assert_eq!(
        session.tool_events()[0].state(),
        &crate::ToolExecutionState::Running
    );
    assert!(!session.start_tool_call(run, &call.id));

    let result = ToolResult {
        call_id: call.id.clone(),
        status: crate::ToolResultStatus::Success,
        content: "contents".to_string(),
        truncated: false,
    };
    assert!(session.complete_tool_call(run, result.clone()));
    assert_eq!(
        session.tool_events()[0].state(),
        &crate::ToolExecutionState::Completed(result.clone())
    );
    assert!(!session.complete_tool_call(run, result));
    assert!(!session.tool_call_is_pending(run, &call.id));
}

#[test]
fn accumulates_usage_but_rejects_a_different_run() {
    let mut session = AgentSession::default();
    let run = session.begin("question".to_string()).unwrap();
    let first = TokenUsage {
        input: 120,
        output: 30,
        total: 150,
    };
    let second = TokenUsage {
        input: 80,
        output: 20,
        total: 100,
    };

    assert!(session.record_usage(run, first));
    assert!(session.record_usage(run, second));
    assert!(!session.record_usage(RunId(run.0 + 1), first));
    assert_eq!(
        session.usage(),
        TokenUsage {
            input: 200,
            output: 50,
            total: 250,
        }
    );
    assert_eq!(session.latest_usage(), Some(second));
    assert_eq!(session.latest_usage_run(), Some(run));
}

#[test]
fn provider_history_flattens_answered_turns_without_replaying_thinking() {
    let mut session = AgentSession::default();
    let first = session.begin("first question".to_string()).unwrap();
    session.append_thinking_delta(first, "hidden reasoning");
    session.append_delta(first, "first answer");
    session.complete(first);

    let failed = session.begin("unanswered failure".to_string()).unwrap();
    session.fail(failed, "provider failed".to_string());

    let cancelled = session.begin("partial question".to_string()).unwrap();
    session.append_delta(cancelled, "partial answer");
    session.cancel();

    let expected = vec![
        ProviderMessage::user("first question".to_string()),
        ProviderMessage::assistant("first answer".to_string(), Vec::new()),
        ProviderMessage::user("partial question".to_string()),
        ProviderMessage::assistant("partial answer".to_string(), Vec::new()),
    ];
    assert_eq!(session.provider_history(), expected);

    session.begin("active question".to_string()).unwrap();
    assert_eq!(session.provider_history(), expected);
}

#[test]
fn provider_history_replays_completed_tool_evidence_before_the_answer() {
    let mut session = AgentSession::default();
    let run = session.begin("fix main.rs".to_string()).unwrap();
    let call = ToolCall {
        id: "edit-1".to_string(),
        name: "edit".to_string(),
        arguments: "{\"old_text\":\"old\"}".to_string(),
    };
    let result = ToolResult {
        call_id: call.id.clone(),
        status: crate::ToolResultStatus::Success,
        content: "edited main.rs".to_string(),
        truncated: false,
    };
    session.record_tool_call(run, &call);
    session.start_tool_call(run, &call.id);
    session.complete_tool_call(run, result.clone());
    session.append_delta(run, "fixed");
    session.complete(run);

    assert_eq!(
        session.provider_history(),
        vec![
            ProviderMessage::user("fix main.rs".to_string()),
            ProviderMessage::assistant(String::new(), vec![call]),
            ProviderMessage::tool(result.call_id, result.content),
            ProviderMessage::assistant("fixed".to_string(), Vec::new()),
        ]
    );
}

#[test]
fn stale_compaction_cannot_replace_a_newer_run() {
    let mut session = AgentSession::default();
    let run = session.begin("first".to_string()).unwrap();
    session.append_delta(run, "answer");
    session.complete(run);
    let plan = CompactionPlan {
        reason: CompactionReason::Manual,
        summarized: Vec::new(),
        retained: Vec::new(),
        first_kept_run: None,
        latest_run: Some(run),
        tokens_before: 10,
        retained_tokens: 0,
    };
    assert!(session.apply_compaction(&plan, "summary".to_string()));
    let next = session.begin("next".to_string()).unwrap();
    session.append_delta(next, "new answer");
    session.complete(next);

    assert!(!session.apply_compaction(&plan, "stale".to_string()));
    assert_eq!(session.compaction().unwrap().text, "summary");
}

#[test]
fn restores_finalized_snapshot_and_continues_after_its_latest_run() {
    let snapshot = SessionSnapshot {
        id: SessionId::from("stored-session"),
        run: Some(AgentRun {
            id: RunId(7),
            status: RunStatus::Complete,
        }),
        messages: vec![
            ChatMessage::restored(MessageRole::User, RunId(7), "stored question".to_string()),
            ChatMessage::restored(
                MessageRole::Assistant,
                RunId(7),
                "stored answer".to_string(),
            ),
        ],
        tool_events: vec![ToolEvent::restored(
            RunId(7),
            "read-1".to_string(),
            "read".to_string(),
            "{}".to_string(),
            None,
        )],
        compaction: None,
    };

    let mut session = AgentSession::restore(snapshot).unwrap();

    assert_eq!(session.id(), &SessionId::from("stored-session"));
    assert_eq!(
        session.messages()[1].parts(),
        &[MessagePart::Answer("stored answer".to_string())]
    );
    assert_eq!(session.tool_events().len(), 1);
    assert_eq!(session.begin("next question".to_string()), Some(RunId(8)));
}

#[test]
fn restore_rejects_an_in_progress_run() {
    let result = AgentSession::restore(SessionSnapshot {
        id: SessionId::from("active-session"),
        run: Some(AgentRun {
            id: RunId(2),
            status: RunStatus::Streaming,
        }),
        messages: Vec::new(),
        tool_events: Vec::new(),
        compaction: None,
    });

    assert!(matches!(result, Err(SessionRestoreError::RunInProgress)));
}

#[test]
fn failure_is_visible_as_error_part_without_joining_answer_history() {
    let mut session = AgentSession::default();
    let run = session.begin("question".to_string()).unwrap();

    assert!(session.fail(run, "tool step limit reached".to_string()));

    assert_eq!(session.messages().len(), 2);
    assert_eq!(session.messages()[1].text, "");
    assert_eq!(
        session.messages()[1].parts(),
        &[MessagePart::Error("tool step limit reached".to_string())]
    );
    assert!(session.provider_history().is_empty());
}

#[test]
fn restored_failure_recreates_error_part() {
    let snapshot = SessionSnapshot {
        id: SessionId::from("failed-session"),
        run: Some(AgentRun {
            id: RunId(3),
            status: RunStatus::Failed("stored failure".to_string()),
        }),
        messages: vec![ChatMessage::restored(
            MessageRole::User,
            RunId(3),
            "question".to_string(),
        )],
        tool_events: Vec::new(),
        compaction: None,
    };

    let session = AgentSession::restore(snapshot).unwrap();

    assert_eq!(session.messages().len(), 2);
    assert_eq!(
        session.messages()[1].parts(),
        &[MessagePart::Error("stored failure".to_string())]
    );
}
