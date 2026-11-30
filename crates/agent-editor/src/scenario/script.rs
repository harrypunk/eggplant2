use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use eggplant_agent::{
    AgentError, AgentEvent, AgentProvider, AgentRequest, AgentStreamFuture, ToolCall,
};

/// One scripted provider round, including its terminal result.
#[derive(Debug, Clone)]
pub struct ScenarioRound {
    events: Vec<AgentEvent>,
    result: Result<(), AgentError>,
}

impl ScenarioRound {
    pub fn events(events: Vec<AgentEvent>) -> Self {
        Self {
            events,
            result: Ok(()),
        }
    }

    pub fn answer(text: impl Into<String>) -> Self {
        Self::events(vec![
            AgentEvent::TextDelta(text.into()),
            AgentEvent::Complete,
        ])
    }

    pub fn tool_call(call: ToolCall) -> Self {
        Self::events(vec![
            AgentEvent::ToolCalls(vec![call]),
            AgentEvent::Complete,
        ])
    }

    pub fn failure(events: Vec<AgentEvent>, error: AgentError) -> Self {
        Self {
            events,
            result: Err(error),
        }
    }
}

/// Reusable provider script for headless scenarios, without network or credentials.
#[derive(Debug, Default)]
pub struct ScenarioScript {
    rounds: VecDeque<ScenarioRound>,
}

impl ScenarioScript {
    pub fn new(rounds: Vec<ScenarioRound>) -> Self {
        Self {
            rounds: rounds.into(),
        }
    }

    pub fn provider(self) -> Arc<dyn AgentProvider> {
        Arc::new(ScriptedProvider {
            rounds: Mutex::new(self.rounds),
        })
    }
}

#[derive(Debug)]
struct ScriptedProvider {
    rounds: Mutex<VecDeque<ScenarioRound>>,
}

impl AgentProvider for ScriptedProvider {
    fn stream<'a>(
        &'a self,
        _request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async move {
            let round = self
                .rounds
                .lock()
                .unwrap()
                .pop_front()
                .expect("scenario exhausted its provider script");
            round.events.into_iter().for_each(&mut on_event);
            round.result
        })
    }
}
