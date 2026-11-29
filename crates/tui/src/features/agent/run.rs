use std::sync::Arc;

use eggplant_agent::{AgentEvent, RunId};

use crate::{
    data_object::Message,
    manager::effect::{FeatureCompletion, FeatureEffect},
};

pub(crate) use eggplant_agent_editor::{AgentRun as ProviderAgentRun, RunProgress};
#[cfg(test)]
pub(crate) use eggplant_agent_editor::{
    MAX_TOOL_OUTPUT, ProviderRound, RoundAction, RoundTerminal,
};

#[cfg(test)]
use super::{registry::ToolRegistry, tools::ToolContext};
#[cfg(test)]
use eggplant_agent::{
    AgentError, AgentProvider, AgentRequest, CancellationToken, ProviderMessage, RetryExecutor,
    ToolResult, ToolResultStatus,
};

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
