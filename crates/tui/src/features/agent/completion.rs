use eggplant_agent_editor::{ToolExecutionOutcome, ToolExecutionResult, ToolExecutor};

use super::{run::AgentCompletion, runtime::AgentApplyOutcome};
use crate::{
    data_object::Model,
    manager::effect::{Completion, Effect},
};

impl Completion for AgentCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        let run_id = self.run_id;
        let tools = model.agent.tools();
        enum Requested {
            Tool(eggplant_agent::ToolCall),
            Continue,
        }
        let requested = self.events.into_iter().find_map(|event| {
            match model.agent.runtime_mut().apply_event(run_id, event) {
                AgentApplyOutcome::MainThreadToolRequested(call) => Some(Requested::Tool(call)),
                AgentApplyOutcome::ContinuationRequested => Some(Requested::Continue),
                AgentApplyOutcome::None => None,
            }
        });
        let execution = match requested {
            Some(Requested::Continue) => model
                .agent
                .runtime_mut()
                .take_suspension(run_id)
                .and_then(|continuation| {
                    match super::work::resume_run(model, run_id, continuation) {
                        Ok(run) => Some(Effect::feature(run)),
                        Err(error) => {
                            model.agent.runtime_mut().session_mut().fail(run_id, error);
                            None
                        }
                    }
                }),
            Some(Requested::Tool(call)) => {
                let result = ToolExecutor::new(model, tools, run_id, call).execute();
                match result {
                    ToolExecutionResult::Ignored => None,
                    ToolExecutionResult::Completed(outcome) => {
                        let ToolExecutionOutcome { change, resume } = *outcome;
                        Effect::combine(
                            change.and_then(|change| super::adapter::after_edit(model, change)),
                            Some(Effect::feature(resume)),
                        )
                    }
                    ToolExecutionResult::Failed { change } => {
                        change.and_then(|change| super::adapter::after_edit(model, change))
                    }
                }
            }
            None => None,
        };
        Effect::combine(execution, super::storage::persist_finalized(model))
    }
}
