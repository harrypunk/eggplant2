use editor::{BufferId, DocumentFactory, EditorChange, EditorSession, ExactTextReplacement};

use crate::{
    AgentBufferId, AgentChange, AgentEditorError, AgentHost, CreateTextFile,
    WorkspaceTextReplacement,
};

/// Application-integrator adapter for editor-backed agent hosts.
///
/// Borrowing keeps ownership with the TUI `Model` or a headless scenario runner.
pub struct EditorHost<'a> {
    editor: &'a mut EditorSession,
}

impl<'a> EditorHost<'a> {
    pub fn new(editor: &'a mut EditorSession) -> Self {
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
        &mut self,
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

impl AgentHost for EditorHost<'_> {
    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<AgentChange, AgentEditorError> {
        self.replace(request).map(agent_change)
    }

    fn create_text_file(
        &mut self,
        request: CreateTextFile,
    ) -> Result<AgentChange, AgentEditorError> {
        let target =
            app::workspace::CreateTarget::parse(request.relative().to_string_lossy().as_ref())
                .map_err(AgentEditorError::new)?;
        let path = app::workspace::create_target(request.root(), &target).map_err(|error| {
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

fn agent_change(change: EditorChange) -> AgentChange {
    AgentChange {
        buffer_id: AgentBufferId::from_raw(change.buffer_id.as_raw()),
        path: change.path,
        revision: change.revision,
    }
}
