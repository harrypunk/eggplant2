use std::sync::Arc;

use editor::EditorChange;
use eggplant_agent_editor::{
    AgentChange, AgentEditorError, AgentHost, AgentRuntime, CreateTextFile, EditorHost,
    ToolContext, ToolExecutionContext, WorkspaceTextReplacement,
};

use crate::{
    data_object::{Model, StatusMessage},
    manager::effect::Effect,
};

use super::{
    ui_state::AgentUiState,
    work::{InterruptionContext, SubmissionContext},
};

impl SubmissionContext for Model {
    fn runtime(&self) -> &AgentRuntime {
        self.agent.runtime()
    }

    fn runtime_mut(&mut self) -> &mut AgentRuntime {
        self.agent.runtime_mut()
    }

    fn ui(&self) -> &AgentUiState {
        self.agent.ui()
    }

    fn ui_mut(&mut self) -> &mut AgentUiState {
        self.agent.ui_mut()
    }

    fn submission_surface(&self) -> Option<super::surface::AgentSurface> {
        super::surface::active(self)
    }

    fn project_available(&self) -> bool {
        self.workspace.is_some()
    }

    fn tool_context(&self) -> Option<ToolContext> {
        super::context::tool_context(self)
    }

    fn tools(&self) -> Arc<dyn eggplant_agent_editor::AgentToolRuntime> {
        self.agent.tools()
    }

    fn execute_prompt_command(
        &mut self,
        invocation: super::PromptCommandInvocation,
    ) -> Option<Effect> {
        super::execute(self, &invocation)
    }

    fn compact_submission(&mut self, accepted: &super::work::AcceptedSubmission) -> Option<Effect> {
        super::compaction::prepare_submission(self, accepted.clone())
    }

    fn notify(&mut self, message: String) -> Option<Effect> {
        notify(self, message)
    }
}

impl InterruptionContext for Model {
    fn runtime(&self) -> &AgentRuntime {
        self.agent.runtime()
    }

    fn runtime_mut(&mut self) -> &mut AgentRuntime {
        self.agent.runtime_mut()
    }

    fn persist_finalized(&mut self) -> Option<Effect> {
        super::storage::persist_finalized(self)
    }
}

impl ToolExecutionContext for Model {
    fn runtime(&self) -> &AgentRuntime {
        self.agent.runtime()
    }

    fn runtime_mut(&mut self) -> &mut AgentRuntime {
        self.agent.runtime_mut()
    }

    fn tool_context(&self) -> Option<ToolContext> {
        super::context::tool_context(self)
    }

    fn host(&mut self) -> &mut dyn AgentHost {
        self
    }
}

pub(super) fn after_edit(model: &mut Model, change: EditorChange) -> Option<Effect> {
    Effect::combine(
        crate::buffer::save_if_dirty(model, change.buffer_id),
        crate::code_navigation::synchronize_buffer(model, change.buffer_id),
    )
}

impl AgentHost for Model {
    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<AgentChange, AgentEditorError> {
        EditorHost::new(&mut self.editor).replace_workspace_text(request)
    }

    fn create_text_file(
        &mut self,
        request: CreateTextFile,
    ) -> Result<AgentChange, AgentEditorError> {
        EditorHost::new(&mut self.editor).create_text_file(request)
    }
}

pub(super) fn notify(model: &mut Model, message: String) -> Option<Effect> {
    Some(crate::notifications::publish_status(
        model,
        StatusMessage::info(message),
        Some("Agent"),
    ))
}
