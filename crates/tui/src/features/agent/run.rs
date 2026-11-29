use std::sync::Arc;

use eggplant_agent::{AgentContinuation, AgentEvent, CancellationToken, RunId};

use super::EditorContext;
use crate::{
    data_object::Message,
    manager::effect::{FeatureCompletion, FeatureEffect},
};

pub(crate) use app::agent::{AgentRun as ProviderAgentRun, MAX_TOOL_OUTPUT, RunProgress};
#[cfg(test)]
pub(crate) use app::agent::{ProviderRound, RoundAction, RoundTerminal};

#[cfg(test)]
use super::{registry::ToolRegistry, tools::ToolContext};
#[cfg(test)]
use eggplant_agent::{
    AgentError, AgentProvider, AgentRequest, ProviderMessage, RetryExecutor, ToolResult,
    ToolResultStatus,
};

/// Interactive identity and lifecycle data owned by one foreground provider run.
#[derive(Debug)]
pub(crate) struct AgentRunState {
    id: RunId,
    started_at: i64,
    editor_context: Option<EditorContext>,
    cancellation: CancellationToken,
    suspension: Option<AgentContinuation>,
}

impl AgentRunState {
    pub(crate) fn new(id: RunId, started_at: i64, editor_context: Option<EditorContext>) -> Self {
        Self {
            id,
            started_at,
            editor_context,
            cancellation: CancellationToken::default(),
            suspension: None,
        }
    }

    fn matches(&self, run_id: RunId) -> bool {
        self.id == run_id
    }

    pub(crate) fn started_at(&self, run_id: RunId) -> Option<i64> {
        self.matches(run_id).then_some(self.started_at)
    }

    pub(crate) fn editor_context(&self, run_id: RunId) -> Option<&EditorContext> {
        self.matches(run_id)
            .then_some(self.editor_context.as_ref())
            .flatten()
    }

    pub(crate) fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub(crate) fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub(crate) fn suspend(&mut self, run_id: RunId, continuation: AgentContinuation) {
        if self.matches(run_id) {
            self.suspension = Some(continuation);
        }
    }

    pub(crate) fn take_suspension(&mut self, run_id: RunId) -> Option<AgentContinuation> {
        self.matches(run_id)
            .then_some(self.suspension.take())
            .flatten()
    }

    pub(crate) fn clear_suspension(&mut self) {
        self.suspension = None;
    }
}

/// Terminal effect adapter for the UI-neutral application agent run.
impl FeatureEffect for ProviderAgentRun {
    fn perform(self: Box<Self>) -> Message {
        let run_id = self.run_id;
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let output = events.clone();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("agent runtime must build")
            .block_on(self.drive(move |event| {
                if let Ok(mut current) = output.lock() {
                    current.push(event);
                }
            }));
        let events = events.lock().unwrap().clone();
        Message::FeatureCompletion(FeatureCompletion::new(AgentCompletion { run_id, events }))
    }

    fn execute(self: Box<Self>, sender: tokio::sync::mpsc::UnboundedSender<Message>) {
        tokio::spawn(async move {
            let run_id = self.run_id;
            let event_sender = sender.clone();
            self.drive(move |event| {
                let _ = event_sender.send(Message::FeatureCompletion(FeatureCompletion::new(
                    AgentCompletion {
                        run_id,
                        events: vec![event],
                    },
                )));
            })
            .await;
        });
    }
}

pub(crate) struct AgentCompletion {
    pub(crate) run_id: RunId,
    pub(crate) events: Vec<AgentEvent>,
}

#[cfg(test)]
mod tests;
