use crate::{
    AgentRun, AgentSession, AgentTimelineEntry, ChatMessage, CompactionPlan, CompactionReason,
    MessageRole, RunId, RunStatus, SessionSnapshot, ToolCall, ToolEvent, ToolExecutionState,
    ToolResult, ToolResultStatus, agent_timeline,
};

fn call(id: &str) -> ToolCall {
    ToolCall {
        id: id.to_string(),
        name: "read".to_string(),
        arguments: r#"{"path":"main.rs"}"#.to_string(),
    }
}

fn result(id: &str) -> ToolResult {
    ToolResult {
        call_id: id.to_string(),
        status: ToolResultStatus::Success,
        content: "contents".to_string(),
        truncated: false,
    }
}

fn labels(entries: &[AgentTimelineEntry<'_>]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match entry {
            AgentTimelineEntry::User { text, .. } => format!("user:{text}"),
            AgentTimelineEntry::Thinking { text, .. } => format!("thinking:{text}"),
            AgentTimelineEntry::Answer { text, .. } => format!("answer:{text}"),
            AgentTimelineEntry::Tool(event) => format!("tool:{}", event.name),
            AgentTimelineEntry::Compaction(_) => "compaction".to_string(),
            AgentTimelineEntry::Error { text, .. } => format!("error:{text}"),
        })
        .collect()
}

#[test]
fn thinking_answer_tool_and_follow_up_answer_keep_arrival_order() {
    let mut session = AgentSession::default();
    let run = session.begin("question".to_string()).unwrap();
    session.append_thinking_delta(run, "plan");
    session.append_delta(run, "before");
    session.record_tool_call(run, &call("read-1"));
    session.start_tool_call(run, "read-1");
    session.complete_tool_call(run, result("read-1"));
    assert!(!session.append_delta(RunId(99), "stale"));
    session.append_delta(run, "after");
    session.complete(run);

    assert_eq!(
        labels(&agent_timeline(&session)),
        [
            "user:question",
            "thinking:plan",
            "answer:before",
            "tool:read",
            "answer:after",
        ]
    );
}

#[test]
fn failed_attempt_content_error_and_retry_remain_distinct() {
    let mut session = AgentSession::default();
    let run = session.begin("question".to_string()).unwrap();
    session.append_delta(run, "partial");
    session.fail_attempt(run, "temporary".to_string());
    session.append_delta(run, "fresh");
    session.complete(run);

    assert_eq!(
        labels(&agent_timeline(&session)),
        [
            "user:question",
            "answer:partial",
            "error:temporary",
            "answer:fresh",
        ]
    );
}

#[test]
fn tool_entry_updates_state_without_adding_a_detached_result_entry() {
    let mut session = AgentSession::default();
    let run = session.begin("read".to_string()).unwrap();
    session.record_tool_call(run, &call("read-1"));
    assert!(matches!(
        agent_timeline(&session).last(),
        Some(AgentTimelineEntry::Tool(event))
            if matches!(event.state(), ToolExecutionState::Requested)
    ));

    session.start_tool_call(run, "read-1");
    assert!(matches!(
        agent_timeline(&session).last(),
        Some(AgentTimelineEntry::Tool(event))
            if matches!(event.state(), ToolExecutionState::Running)
    ));
    session.complete_tool_call(run, result("read-1"));
    let entries = agent_timeline(&session);
    assert_eq!(entries.len(), 2);
    assert!(matches!(
        entries.last(),
        Some(AgentTimelineEntry::Tool(event))
            if matches!(event.state(), ToolExecutionState::Completed(_))
    ));
}

#[test]
fn compaction_is_inserted_before_the_first_retained_run_without_deleting_history() {
    let mut session = AgentSession::default();
    for prompt in ["first", "second", "third"] {
        let run = session.begin(prompt.to_string()).unwrap();
        session.append_delta(run, "answer");
        session.complete(run);
    }
    let plan = CompactionPlan {
        reason: CompactionReason::Manual,
        summarized: Vec::new(),
        retained: Vec::new(),
        first_kept_run: Some(RunId(2)),
        latest_run: Some(RunId(3)),
        tokens_before: 100,
        retained_tokens: 20,
    };
    assert!(session.apply_compaction(&plan, "summary".to_string()));

    let entries = agent_timeline(&session);
    assert!(matches!(entries[2], AgentTimelineEntry::Compaction(_)));
    assert!(matches!(
        entries[3],
        AgentTimelineEntry::User {
            run_id: RunId(2),
            ..
        }
    ));
    assert_eq!(session.messages().len(), 6);
}

#[test]
fn multi_run_characterization_preserves_order_through_compaction_and_restore() {
    let mut session = AgentSession::default();
    let first = session.begin("first task".to_string()).unwrap();
    session.append_thinking_delta(first, "plan");
    session.append_delta(first, "before read");
    session.record_tool_call(first, &call("read-1"));
    session.complete_tool_call(first, result("read-1"));
    session.append_delta(first, "after read");
    session.fail_attempt(first, "temporary".to_string());
    session.append_delta(first, "recovered");
    session.complete(first);

    let second = session.begin("second task".to_string()).unwrap();
    session.record_tool_call(second, &call("read-2"));
    session.complete_tool_call(
        second,
        ToolResult {
            status: ToolResultStatus::Error,
            ..result("read-2")
        },
    );
    session.fail(second, "edit failed".to_string());

    let third = session.begin("cancel task".to_string()).unwrap();
    session.append_delta(third, "partial");
    session.cancel();
    let plan = CompactionPlan {
        reason: CompactionReason::Threshold,
        summarized: Vec::new(),
        retained: Vec::new(),
        first_kept_run: Some(second),
        latest_run: Some(third),
        tokens_before: 200,
        retained_tokens: 80,
    };
    assert!(session.apply_compaction(&plan, "earlier summary".to_string()));
    let expected = agent_timeline(&session);
    let labels = labels(&expected);
    let compaction = labels
        .iter()
        .position(|label| label == "compaction")
        .unwrap();
    assert_eq!(labels[compaction + 1], "user:second task");
    assert!(labels.windows(4).any(|window| window
        == [
            "answer:before read",
            "tool:read",
            "answer:after read",
            "error:temporary"
        ]));
    assert!(labels.ends_with(&["user:cancel task".to_string(), "answer:partial".to_string()]));

    let snapshot = SessionSnapshot {
        id: session.id().clone(),
        run: session.run().cloned(),
        messages: session.messages().to_vec(),
        tool_events: session.tool_events().to_vec(),
        compaction: session.compaction().cloned(),
    };
    let restored = AgentSession::restore(snapshot).unwrap();
    assert_eq!(agent_timeline(&restored), expected);
}

#[test]
fn live_snapshot_round_trip_preserves_exact_part_and_tool_order() {
    let mut session = AgentSession::default();
    let run = session.begin("question".to_string()).unwrap();
    session.append_delta(run, "before");
    session.record_tool_call(run, &call("read-1"));
    session.complete_tool_call(run, result("read-1"));
    session.append_delta(run, "after");
    session.complete(run);
    let expected = agent_timeline(&session);
    let snapshot = SessionSnapshot {
        id: session.id().clone(),
        run: session.run().cloned(),
        messages: session.messages().to_vec(),
        tool_events: session.tool_events().to_vec(),
        compaction: None,
    };

    let restored = AgentSession::restore(snapshot).unwrap();

    assert_eq!(agent_timeline(&restored), expected);
}

#[test]
fn legacy_restore_uses_a_deterministic_per_run_fallback() {
    let run = RunId(1);
    let snapshot = SessionSnapshot {
        id: Default::default(),
        run: Some(AgentRun {
            id: run,
            status: RunStatus::Complete,
        }),
        messages: vec![
            ChatMessage::restored(MessageRole::User, run, "question".to_string()),
            ChatMessage::restored(MessageRole::Assistant, run, "answer".to_string()),
        ],
        tool_events: vec![ToolEvent::restored(
            run,
            "read-1".to_string(),
            "read".to_string(),
            "{}".to_string(),
            Some(result("read-1")),
        )],
        compaction: None,
    };

    let restored = AgentSession::restore(snapshot).unwrap();

    assert_eq!(
        labels(&agent_timeline(&restored)),
        ["user:question", "answer:answer", "tool:read"]
    );
}
