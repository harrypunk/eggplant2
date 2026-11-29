use eggplant_agent::{AgentError, CompactionReason, CompactionSettings, CompactionSummary};

use super::*;
use crate::{ConversationSummarizer, SummaryError, SummaryRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionOutcome {
    NotRequired,
    Applied(CompactionSummary),
}

impl AgentRuntime {
    pub async fn compact(
        &mut self,
        reason: CompactionReason,
        settings: CompactionSettings,
    ) -> Result<CompactionOutcome, SummaryError> {
        if self.compacting || self.session.is_running() {
            return Ok(CompactionOutcome::NotRequired);
        }
        let turns = self.session.compacted_turns();
        let plan = self.with_request_context(&turns, "", |request| {
            eggplant_agent::plan_compaction(request, reason, settings)
        });
        let Some(plan) = plan else {
            return Ok(CompactionOutcome::NotRequired);
        };
        let provider = self.provider.clone().ok_or_else(|| {
            SummaryError::Provider(AgentError::configuration(
                "no provider is available for compaction",
            ))
        })?;
        let mut request =
            SummaryRequest::new(plan.summarized.clone(), CancellationToken::default());
        request.previous_summary = self
            .session
            .compaction()
            .map(|compaction| compaction.text.clone());

        self.compacting = true;
        let revision = self.advance_session_revision();
        let summary = ConversationSummarizer::new(provider, self.retry.clone())
            .summarize(request)
            .await;
        self.compacting = false;
        if !self.is_current_session_revision(revision) {
            return Ok(CompactionOutcome::NotRequired);
        }
        let summary = summary?;
        if !self.session.apply_compaction(&plan, summary.text) {
            return Ok(CompactionOutcome::NotRequired);
        }
        self.last_context = None;
        Ok(CompactionOutcome::Applied(
            self.session
                .compaction()
                .expect("compaction was just applied")
                .clone(),
        ))
    }

    pub fn is_compacting(&self) -> bool {
        self.compacting
    }
}

#[cfg(test)]
mod tests;
