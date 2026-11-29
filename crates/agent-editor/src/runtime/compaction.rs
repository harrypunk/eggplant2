use eggplant_agent::{AgentError, CompactionReason, CompactionSettings, CompactionSummary};
use eggplant_agent_storage::CompactionRecord;

use super::*;
use crate::{ConversationSummarizer, Summary, SummaryError, SummaryRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionOutcome {
    NotRequired,
    Applied(CompactionSummary),
}

/// Owned provider work prepared without holding the application model across an await.
#[derive(Debug)]
pub struct PreparedCompaction {
    plan: eggplant_agent::CompactionPlan,
    provider: Arc<dyn AgentProvider>,
    previous_summary: Option<String>,
    session_revision: u64,
    retry: Arc<RetryExecutor>,
    cancellation: CancellationToken,
}

impl PreparedCompaction {
    pub async fn summarize(&self) -> Result<Summary, SummaryError> {
        let mut request =
            SummaryRequest::new(self.plan.summarized.clone(), self.cancellation.clone());
        request.previous_summary = self.previous_summary.clone();
        ConversationSummarizer::new(self.provider.clone(), self.retry.clone())
            .summarize(request)
            .await
    }
}

impl AgentRuntime {
    pub fn prepare_compaction(
        &mut self,
        reason: CompactionReason,
        settings: CompactionSettings,
    ) -> Result<Option<PreparedCompaction>, SummaryError> {
        self.prepare_compaction_for_prompt("", reason, settings)
    }

    pub fn prepare_compaction_for_prompt(
        &mut self,
        prompt: &str,
        reason: CompactionReason,
        settings: CompactionSettings,
    ) -> Result<Option<PreparedCompaction>, SummaryError> {
        if !matches!(self.compaction, CompactionState::Idle) || self.session.is_running() {
            return Ok(None);
        }
        let turns = self.session.compacted_turns();
        let plan = self.with_request_context(&turns, prompt, |request| {
            eggplant_agent::plan_compaction(request, reason, settings)
        });
        self.prepare_plan(plan)
    }

    pub fn prepare_continuation_compaction(
        &mut self,
        run_id: RunId,
        history: &[eggplant_agent::ProviderMessage],
        settings: CompactionSettings,
    ) -> Result<Option<PreparedCompaction>, SummaryError> {
        if !matches!(self.compaction, CompactionState::Idle)
            || self.session.run().map(|run| run.id) != Some(run_id)
            || !self.session.is_running()
        {
            return Ok(None);
        }
        let turns = self.session.compacted_turns();
        let plan = self.with_request_context(&turns, "", |request| {
            eggplant_agent::plan_compaction(
                request.with_follow_up(history),
                CompactionReason::Threshold,
                settings,
            )
        });
        self.prepare_plan(plan)
    }

    fn prepare_plan(
        &mut self,
        plan: Option<eggplant_agent::CompactionPlan>,
    ) -> Result<Option<PreparedCompaction>, SummaryError> {
        let Some(plan) = plan else {
            return Ok(None);
        };
        let provider = self.provider.clone().ok_or_else(|| {
            SummaryError::Provider(AgentError::configuration(
                "no provider is available for compaction",
            ))
        })?;
        let cancellation = CancellationToken::default();
        self.compaction = CompactionState::Running {
            cancellation: cancellation.clone(),
        };
        let session_revision = self.advance_session_revision();
        Ok(Some(PreparedCompaction {
            plan,
            provider,
            previous_summary: self
                .session
                .compaction()
                .map(|compaction| compaction.text.clone()),
            session_revision,
            retry: self.retry.clone(),
            cancellation,
        }))
    }

    pub fn complete_compaction(
        &mut self,
        prepared: PreparedCompaction,
        summary: Result<Summary, SummaryError>,
    ) -> Result<CompactionOutcome, SummaryError> {
        self.compaction = CompactionState::Idle;
        if !self.is_current_session_revision(prepared.session_revision) {
            return Ok(CompactionOutcome::NotRequired);
        }
        let summary = summary?;
        if !self.session.apply_compaction(&prepared.plan, summary.text) {
            return Ok(CompactionOutcome::NotRequired);
        }
        self.last_context = Some(self.context_projection());
        Ok(CompactionOutcome::Applied(
            self.session
                .compaction()
                .expect("compaction was just applied")
                .clone(),
        ))
    }

    pub fn compaction_record(&self, now: i64) -> Option<CompactionRecord> {
        self.session
            .compaction()
            .cloned()
            .map(|summary| CompactionRecord::new(self.session.id().clone(), now, summary))
    }

    pub async fn compact(
        &mut self,
        reason: CompactionReason,
        settings: CompactionSettings,
        now: i64,
    ) -> Result<CompactionOutcome, SummaryError> {
        let Some(prepared) = self.prepare_compaction(reason, settings)? else {
            return Ok(CompactionOutcome::NotRequired);
        };
        let summary = prepared.summarize().await;
        let outcome = self.complete_compaction(prepared, summary)?;
        if matches!(outcome, CompactionOutcome::Applied(_)) {
            self.persist_compaction(now).await?;
        }
        Ok(outcome)
    }

    async fn persist_compaction(&self, now: i64) -> Result<(), SummaryError> {
        let Some(store) = self.compaction_store.clone() else {
            return Ok(());
        };
        let Some(record) = self.compaction_record(now) else {
            return Ok(());
        };
        store
            .put_compaction(record, CancellationToken::default())
            .await
            .map_err(|error| SummaryError::Storage(error.to_string()))
    }

    pub fn cancel_compaction(&self) -> bool {
        match &self.compaction {
            CompactionState::Running { cancellation } => {
                cancellation.cancel();
                true
            }
            CompactionState::Idle => false,
        }
    }

    pub fn is_compacting(&self) -> bool {
        matches!(self.compaction, CompactionState::Running { .. })
    }
}

#[cfg(test)]
mod tests;
