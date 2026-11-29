use crate::{ToolCall, ToolResult, ToolResultStatus};

use super::*;

fn turn(id: u64, text: &str) -> ConversationTurn {
    ConversationTurn {
        run_id: RunId(id),
        user: text.to_string(),
        answer: format!("answer-{id}"),
        tool_calls: Vec::new(),
        tool_results: Vec::new(),
    }
}

fn plan(
    turns: &[ConversationTurn],
    capacity: Option<u64>,
    keep_recent: u64,
    reason: CompactionReason,
) -> Option<CompactionPlan> {
    let estimator = EstimatedTokens;
    let request = RequestContext::new(turns, "").with_estimator(&estimator);
    let request = match capacity {
        Some(capacity) => request.with_capacity(ContextCapacity::new(capacity)),
        None => request,
    };
    plan_compaction(
        request,
        reason,
        CompactionSettings {
            enabled: true,
            reserve_tokens: 10,
            keep_recent_tokens: keep_recent,
        },
    )
}

#[test]
fn threshold_is_strict_and_requires_known_capacity() {
    let turns = [turn(1, &"x".repeat(40)), turn(2, &"x".repeat(40))];
    assert!(plan(&turns, Some(34), 12, CompactionReason::Threshold).is_none());
    assert!(plan(&turns, None, 12, CompactionReason::Threshold).is_none());

    let plan = plan(&turns, Some(33), 12, CompactionReason::Threshold).unwrap();
    assert_eq!(plan.summarized, [turn(1, &"x".repeat(40))]);
    assert_eq!(plan.retained, [turn(2, &"x".repeat(40))]);
    assert_eq!(plan.first_kept_run, Some(RunId(2)));
}

#[test]
fn manual_compaction_needs_no_capacity_and_keeps_tool_evidence_with_its_turn() {
    let mut latest = turn(3, "latest");
    latest.tool_calls.push(ToolCall {
        id: "read-1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    });
    latest.tool_results.push(ToolResult {
        call_id: "read-1".to_string(),
        status: ToolResultStatus::Success,
        content: "contents".to_string(),
        truncated: false,
    });
    let turns = [turn(1, "first"), turn(2, "second"), latest];

    let plan = plan(&turns, None, 10, CompactionReason::Manual).unwrap();

    assert_eq!(plan.reason, CompactionReason::Manual);
    assert_eq!(plan.summarized.len(), 2);
    assert_eq!(plan.retained, [turns[2].clone()]);
}

#[test]
fn disabled_or_oversized_split_turn_is_not_a_fake_plan() {
    let turns = [turn(1, &"x".repeat(100))];
    assert!(plan(&turns, None, 10, CompactionReason::Manual).is_none());
    assert!(
        plan_compaction(
            RequestContext::new(&turns, ""),
            CompactionReason::Manual,
            CompactionSettings {
                enabled: false,
                ..CompactionSettings::default()
            },
        )
        .is_none()
    );
}
