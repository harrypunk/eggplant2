use std::sync::Arc;

use editor::{BufferId, DocumentFactory, EditorChange, EditorSession, ExactTextReplacement};
use eggplant_agent_editor::{
    AgentBufferId, AgentChange, AgentEditorError, AgentHost, AgentRuntime, CreateTextFile,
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

fn agent_change(change: EditorChange) -> AgentChange {
    AgentChange {
        buffer_id: AgentBufferId::from_raw(change.buffer_id.as_raw()),
        path: change.path,
        revision: change.revision,
    }
}

struct WorkspaceEditor<'a> {
    editor: &'a mut EditorSession,
}

impl<'a> WorkspaceEditor<'a> {
    fn new(editor: &'a mut EditorSession) -> Self {
        Self { editor }
    }

    fn target(&mut self, path: &std::path::Path) -> Result<BufferId, AgentEditorError> {
        if let Some(buffer_id) = self
            .editor
            .file_buffer_ids()
            .into_iter()
            .find(|buffer| self.editor.buffer_path(*buffer) == Some(path))
        {
            return Ok(buffer_id);
        }
        let document = DocumentFactory::new()
            .open(path)
            .map_err(|error| AgentEditorError::new(error.to_string()))?;
        Ok(self.editor.insert_document(document))
    }

    fn replace(
        mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<EditorChange, AgentEditorError> {
        let previous = self.editor.active_buffer();
        let binding = request.binding();
        let buffer_id = match binding {
            Some(binding) => BufferId::from_raw(binding.buffer_id.as_raw()),
            None => self.target(request.path())?,
        };
        let expected_revision = match binding {
            Some(binding) => binding.revision,
            None => self
                .editor
                .buffer_version(buffer_id)
                .ok_or_else(|| AgentEditorError::new("workspace edit target has no revision"))?,
        };
        let change = self.editor.replace_exact_text(ExactTextReplacement {
            buffer_id,
            path: request.path(),
            expected_revision,
            old_text: request.old_text(),
            new_text: request.new_text(),
        });
        if let Some(previous) = previous.filter(|previous| *previous != buffer_id) {
            self.editor
                .activate_buffer(previous)
                .map_err(|error| AgentEditorError::new(error.to_string()))?;
        }
        change.map_err(|error| AgentEditorError::new(error.to_string()))
    }
}

impl AgentHost for Model {
    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<AgentChange, AgentEditorError> {
        WorkspaceEditor::new(&mut self.editor)
            .replace(request)
            .map(agent_change)
    }

    fn create_text_file(
        &mut self,
        request: CreateTextFile,
    ) -> Result<AgentChange, AgentEditorError> {
        let target =
            app::workspace::CreateTarget::parse(request.relative().to_string_lossy().as_ref())
                .map_err(AgentEditorError::new)?;
        let path = crate::filesystem::create(request.root(), &target).map_err(|error| {
            AgentEditorError::new(format!(
                "failed to create `{}`: {error}",
                request.relative().display()
            ))
        })?;
        let document = DocumentFactory::new()
            .open(&path)
            .map_err(|error| AgentEditorError::new(error.to_string()))?;
        self.editor
            .create_file_document(document, request.content())
            .map(agent_change)
            .map_err(|error| AgentEditorError::new(error.to_string()))
    }
}

pub(super) fn notify(model: &mut Model, message: String) -> Option<Effect> {
    Some(crate::notifications::publish_status(
        model,
        StatusMessage::info(message),
        Some("Agent"),
    ))
}
