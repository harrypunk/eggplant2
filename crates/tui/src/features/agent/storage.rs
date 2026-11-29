use std::sync::Arc;

use eggplant_agent::{CancellationToken, RunId, SessionId};
use eggplant_agent_editor::{Finalization, finalized_run};
use eggplant_agent_storage::{FinalizedRun, SessionStore, StorageError};

use crate::{
    data_object::{Message, Model, StatusMessage},
    manager::effect::{Completion, Effect, FeatureCompletion, FeatureEffect},
};

#[cfg(test)]
use eggplant_agent::{AgentRun, MessageRole, SessionSnapshot};
#[cfg(test)]
use eggplant_agent_editor::{AgentRuntime, FinalizationError, load_session_page};
pub use eggplant_agent_editor::{LoadedSession, load_session, load_session_with_compactions};

pub fn persist_finalized(model: &mut Model) -> Option<Effect> {
    let store = model.agent.runtime().session_store()?;
    let workspace = model.workspace.as_ref().map(|workspace| workspace.root());
    match finalized_run(
        model.agent.runtime(),
        workspace,
        chrono::Utc::now().timestamp_millis(),
    ) {
        Finalization::NotFinalized => None,
        Finalization::Invalid(error) => Some(crate::notifications::publish_status(
            model,
            StatusMessage::error(format!("Agent session storage failed: {error}")),
            Some("Agent"),
        )),
        Finalization::Ready(run) => {
            let run = (*run).bounded();
            Some(Effect::feature(StorageEffect {
                store,
                session_id: run.session.id.clone(),
                run_id: run.run.id,
                run,
            }))
        }
    }
}

struct StorageEffect {
    store: Arc<dyn SessionStore>,
    session_id: SessionId,
    run_id: RunId,
    run: FinalizedRun,
}

impl StorageEffect {
    async fn perform_async(self) -> StorageCompletion {
        let result = self
            .store
            .finalize_run(self.run, CancellationToken::default())
            .await;
        StorageCompletion {
            session_id: self.session_id,
            run_id: self.run_id,
            result,
        }
    }
}

impl FeatureEffect for StorageEffect {
    fn perform(self: Box<Self>) -> Message {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("session storage runtime must build")
            .block_on(self.perform_async())
            .into_message()
    }

    fn execute(self: Box<Self>, sender: tokio::sync::mpsc::UnboundedSender<Message>) {
        tokio::spawn(async move {
            let _ = sender.send(self.perform_async().await.into_message());
        });
    }
}

struct StorageCompletion {
    session_id: SessionId,
    run_id: RunId,
    result: Result<(), StorageError>,
}

impl StorageCompletion {
    fn into_message(self) -> Message {
        Message::FeatureCompletion(FeatureCompletion::new(self))
    }
}

impl Completion for StorageCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        model
            .agent
            .runtime_mut()
            .complete_storage(
                &self.session_id,
                self.run_id,
                self.result.map_err(|error| error.to_string()),
            )
            .map(|error| {
                let error = error.chars().take(512).collect::<String>();
                crate::notifications::publish_status(
                    model,
                    StatusMessage::error(format!("Agent session storage failed: {error}")),
                    Some("Agent"),
                )
            })
    }
}

#[cfg(test)]
mod tests;
