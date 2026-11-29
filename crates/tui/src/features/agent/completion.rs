use eggplant_agent_editor::{ToolExecutionOutcome, ToolExecutor};

use super::{run::AgentCompletion, runtime::AgentApplyOutcome};
use crate::{
    data_object::Model,
    manager::effect::{Completion, Effect},
};

impl Completion for AgentCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        let run_id = self.run_id;
        let tools = model.agent.tools();
        let execution = self.events.into_iter().find_map(|event| {
            match model.agent.runtime_mut().apply_event(run_id, event) {
                AgentApplyOutcome::MainThreadToolRequested(call) => Some(call),
                AgentApplyOutcome::None => None,
            }
        });
        let execution =
            execution.and_then(|call| ToolExecutor::new(model, tools, run_id, call).execute());
        let execution = execution.and_then(|outcome| {
            let ToolExecutionOutcome { change, resume } = outcome;
            Effect::combine(
                change.and_then(|change| super::adapter::after_edit(model, change)),
                Some(Effect::feature(resume)),
            )
        });
        Effect::combine(execution, super::storage::persist_finalized(model))
    }
}
