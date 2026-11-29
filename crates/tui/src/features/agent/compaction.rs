use std::{future::Future, sync::Arc};

use eggplant_agent::{CompactionReason, CompactionSettings, RunId};
use eggplant_agent_editor::{
    AgentRun, CompactionOutcome, PreparedCompaction, Summary, SummaryError,
};
use eggplant_agent_storage::{CompactionRecord, CompactionStore};

use crate::{
    data_object::Model,
    manager::effect::{Completion, Effect, FeatureCompletion, FeatureEffect},
};

use super::work::AcceptedSubmission;

/// Explicit user-requested compaction; provider work stays outside the main update.
pub(crate) fn compact(model: &mut Model) -> Option<Effect> {
    match model
        .agent
        .runtime_mut()
        .prepare_compaction(CompactionReason::Manual, CompactionSettings::default())
    {
        Ok(Some(prepared)) => Some(compaction_effect(prepared, Continuation::Manual)),
        Ok(None) => super::adapter::notify(model, "No compaction is needed".to_string()),
        Err(error) => failure(model, error),
    }
}

/// Compact before accepting a new prompt, leaving the draft untouched until completion.
pub(crate) fn prepare_submission(
    model: &mut Model,
    accepted: AcceptedSubmission,
) -> Option<Effect> {
    match model.agent.runtime_mut().prepare_compaction_for_prompt(
        &accepted.prompt,
        CompactionReason::Threshold,
        CompactionSettings::default(),
    ) {
        Ok(Some(prepared)) => Some(compaction_effect(prepared, Continuation::Submit(accepted))),
        Ok(None) => None,
        Err(error) => failure(model, error),
    }
}

/// Resume an immediate-tool continuation through the same threshold gate as editor tools.
pub(crate) fn continue_suspended(model: &mut Model, run_id: RunId) -> Option<Effect> {
    let continuation = model.agent.runtime_mut().take_suspension(run_id)?;
    match super::work::resume_run(model, run_id, continuation) {
        Ok(run) => continue_run(model, run),
        Err(error) => fail_run(model, run_id, error),
    }
}

/// Resume an owned post-tool run only after any required compaction has completed.
pub(crate) fn continue_run(model: &mut Model, run: AgentRun) -> Option<Effect> {
    let run_id = run.run_id;
    match model.agent.runtime_mut().prepare_continuation_compaction(
        run_id,
        &run.progress.history,
        CompactionSettings::default(),
    ) {
        Ok(Some(prepared)) => Some(compaction_effect(prepared, Continuation::Resume(run))),
        Ok(None) => Some(Effect::feature(run)),
        Err(error) => Continuation::Resume(run).failure(model, error),
    }
}

fn compaction_effect(prepared: PreparedCompaction, after: Continuation) -> Effect {
    Effect::feature(CompactEffect { prepared, after })
}

struct CompactEffect {
    prepared: PreparedCompaction,
    after: Continuation,
}

impl FeatureEffect for CompactEffect {
    fn perform(self: Box<Self>) -> crate::data_object::Message {
        let result = block_on(self.prepared.summarize());
        crate::data_object::Message::FeatureCompletion(FeatureCompletion::new(CompactCompletion {
            prepared: self.prepared,
            result,
            after: self.after,
        }))
    }
}

struct CompactCompletion {
    prepared: PreparedCompaction,
    result: Result<Summary, SummaryError>,
    after: Continuation,
}

impl Completion for CompactCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        match model
            .agent
            .runtime_mut()
            .complete_compaction(self.prepared, self.result)
        {
            Ok(CompactionOutcome::Applied(_)) => self.after.applied(model),
            Ok(CompactionOutcome::NotRequired) => self.after.stale(model),
            Err(error) => self.after.failure(model, error),
        }
    }
}

enum Continuation {
    Manual,
    Submit(AcceptedSubmission),
    Resume(AgentRun),
}

impl Continuation {
    fn applied(self, model: &mut Model) -> Option<Effect> {
        let now = chrono::Utc::now().timestamp_millis();
        let persistence = model
            .agent
            .runtime()
            .compaction_record(now)
            .zip(model.agent.runtime().compaction_store());
        match persistence {
            Some((record, store)) => Some(Effect::feature(PersistCompaction {
                store,
                record,
                after: self,
            })),
            None => self.success(model),
        }
    }

    fn success(self, model: &mut Model) -> Option<Effect> {
        match self {
            Self::Manual => super::adapter::notify(model, "Context compacted".to_string()),
            Self::Submit(accepted) => match model.agent.prompt().trim() == accepted.prompt {
                true => super::work::start_run(model, accepted),
                false => super::adapter::notify(
                    model,
                    "Prompt changed during compaction; submit it again".to_string(),
                ),
            },
            Self::Resume(mut run) => {
                run.progress = run
                    .progress
                    .rebase_history(model.agent.runtime().provider_history());
                Some(Effect::feature(run))
            }
        }
    }

    fn stale(self, model: &mut Model) -> Option<Effect> {
        match self {
            Self::Manual => None,
            Self::Submit(_) => super::adapter::notify(
                model,
                "Compaction became stale; the prompt was not submitted".to_string(),
            ),
            Self::Resume(run) => fail_run(
                model,
                run.run_id,
                "context compaction became stale before continuation".to_string(),
            ),
        }
    }

    fn failure(self, model: &mut Model, error: SummaryError) -> Option<Effect> {
        match self {
            Self::Manual | Self::Submit(_) => failure(model, error),
            Self::Resume(run) => {
                let run_id = run.run_id;
                match error {
                    SummaryError::Cancelled => {
                        model.agent.runtime_mut().session_mut().cancel();
                        Effect::combine(
                            failure(model, SummaryError::Cancelled),
                            super::storage::persist_finalized(model),
                        )
                    }
                    error => fail_run(model, run_id, format!("context compaction failed: {error}")),
                }
            }
        }
    }
}

struct PersistCompaction {
    store: Arc<dyn CompactionStore>,
    record: CompactionRecord,
    after: Continuation,
}

impl FeatureEffect for PersistCompaction {
    fn perform(self: Box<Self>) -> crate::data_object::Message {
        let result = block_on(
            self.store
                .put_compaction(self.record, eggplant_agent::CancellationToken::default()),
        )
        .map_err(|error| error.to_string());
        crate::data_object::Message::FeatureCompletion(FeatureCompletion::new(PersistCompletion {
            result,
            after: self.after,
        }))
    }
}

struct PersistCompletion {
    result: Result<(), String>,
    after: Continuation,
}

impl Completion for PersistCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        match self.result {
            Ok(()) => self.after.success(model),
            Err(error) => {
                model
                    .agent
                    .runtime_mut()
                    .report_storage_error(format!("Compaction storage failed: {error}"));
                self.after.failure(model, SummaryError::Storage(error))
            }
        }
    }
}

fn fail_run(model: &mut Model, run_id: RunId, error: String) -> Option<Effect> {
    model.agent.runtime_mut().session_mut().fail(run_id, error);
    model.agent.runtime_mut().clear_suspension();
    Effect::combine(
        super::adapter::notify(model, "Agent continuation failed".to_string()),
        super::storage::persist_finalized(model),
    )
}

fn failure(model: &mut Model, error: SummaryError) -> Option<Effect> {
    super::adapter::notify(model, format!("Compaction failed: {error}"))
}

fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("compaction runtime must build")
        .block_on(future)
}

#[cfg(test)]
mod tests;
