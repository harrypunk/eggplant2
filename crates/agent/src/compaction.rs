use std::collections::VecDeque;

use crate::{
    ContextCapacity, ConversationTurn, EstimatedTokens, RequestContext, RunId, TokenEstimator,
};

/// Pi-compatible defaults for reserving response space and retaining recent work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionSettings {
    pub enabled: bool,
    pub reserve_tokens: u64,
    pub keep_recent_tokens: u64,
}

impl Default for CompactionSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            reserve_tokens: 16_384,
            keep_recent_tokens: 20_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionReason {
    Threshold,
    Manual,
}

/// A safe whole-turn cut. Summarization and persistence are separate consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionPlan {
    pub reason: CompactionReason,
    pub summarized: Vec<ConversationTurn>,
    pub retained: Vec<ConversationTurn>,
    pub first_kept_run: Option<RunId>,
    pub latest_run: Option<RunId>,
    pub tokens_before: u64,
    pub retained_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionSummary {
    pub text: String,
    pub reason: CompactionReason,
    pub first_kept_run: Option<RunId>,
    pub tokens_before: u64,
    pub retained_tokens: u64,
}

impl CompactionSummary {
    pub fn new(plan: &CompactionPlan, text: String) -> Self {
        Self {
            text,
            reason: plan.reason,
            first_kept_run: plan.first_kept_run,
            tokens_before: plan.tokens_before,
            retained_tokens: plan.retained_tokens,
        }
    }
}

/// Select a compaction cut without mutating session state or contacting a provider.
pub fn plan_compaction(
    request: RequestContext<'_>,
    reason: CompactionReason,
    settings: CompactionSettings,
) -> Option<CompactionPlan> {
    if !settings.enabled || request.turns.is_empty() {
        return None;
    }
    let tokens_before = estimate_request(&request);
    if reason == CompactionReason::Threshold
        && !exceeds_threshold(request.capacity, tokens_before, settings.reserve_tokens)
    {
        return None;
    }

    let retained_turns = retained_turns(request.turns, settings.keep_recent_tokens)?;
    let first = request.turns.len() - retained_turns.len();
    if first == 0 {
        return None;
    }
    Some(CompactionPlan {
        reason,
        summarized: request.turns[..first].to_vec(),
        retained: retained_turns.clone(),
        first_kept_run: request.turns.get(first).map(|turn| turn.run_id),
        latest_run: request.turns.last().map(|turn| turn.run_id),
        tokens_before,
        retained_tokens: retained_turns
            .iter()
            .map(estimated_turn_tokens)
            .sum::<u64>()
            .saturating_add(estimate_prompt_tokens(request.prompt)),
    })
}

fn exceeds_threshold(capacity: Option<ContextCapacity>, tokens: u64, reserve: u64) -> bool {
    capacity.is_some_and(|capacity| tokens > capacity.input_tokens.saturating_sub(reserve))
}

fn estimate_request(request: &RequestContext<'_>) -> u64 {
    let default = EstimatedTokens;
    request
        .estimator
        .unwrap_or(&default)
        .estimate_with_usage(
            crate::TokenInput {
                turns: request.turns,
                history: request.history,
                prompt: request.prompt,
            },
            request.measured_usage,
            request.usage_run_id,
        )
        .unwrap_or(0)
}

/// Return the newest complete turns that fit, or decline a split oversized turn.
fn retained_turns(turns: &[ConversationTurn], budget: u64) -> Option<Vec<ConversationTurn>> {
    let mut used = 0u64;
    let mut retained = VecDeque::new();
    for turn in turns.iter().rev() {
        let tokens = estimated_turn_tokens(turn);
        if tokens > budget || used.saturating_add(tokens) > budget {
            if retained.is_empty() {
                return None;
            }
            break;
        }
        used = used.saturating_add(tokens);
        retained.push_front(turn.clone());
    }
    Some(retained.into())
}

fn estimated_turn_tokens(turn: &ConversationTurn) -> u64 {
    EstimatedTokens
        .estimate(crate::TokenInput {
            turns: std::slice::from_ref(turn),
            history: &[],
            prompt: "",
        })
        .unwrap_or(0)
}

fn estimate_prompt_tokens(prompt: &str) -> u64 {
    prompt.len().div_ceil(4) as u64
}

#[cfg(test)]
mod tests;
