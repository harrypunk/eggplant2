use std::{fmt, path::PathBuf};

use crate::AgentBufferId;

/// High-level request to create a workspace file through the host's safe document flow.
#[derive(Debug, Clone)]
pub struct CreateTextFile {
    root: PathBuf,
    relative: PathBuf,
    content: String,
}

impl CreateTextFile {
    pub fn new(root: PathBuf, relative: PathBuf, content: String) -> Self {
        Self {
            root,
            relative,
            content,
        }
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub fn relative(&self) -> &std::path::Path {
        &self.relative
    }

    pub fn content(&self) -> &str {
        &self.content
    }
}

/// Optional captured open-buffer identity and revision for an exact replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferBinding {
    pub buffer_id: AgentBufferId,
    pub revision: i32,
}

#[derive(Debug, Clone)]
pub struct WorkspaceTextReplacement {
    path: PathBuf,
    old_text: String,
    new_text: String,
    binding: Option<BufferBinding>,
}

impl WorkspaceTextReplacement {
    pub fn new(path: PathBuf, old_text: String, new_text: String) -> Self {
        Self {
            path,
            old_text,
            new_text,
            binding: None,
        }
    }

    pub fn with_buffer(mut self, buffer_id: AgentBufferId, revision: i32) -> Self {
        self.binding = Some(BufferBinding {
            buffer_id,
            revision,
        });
        self
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn old_text(&self) -> &str {
        &self.old_text
    }

    pub fn new_text(&self) -> &str {
        &self.new_text
    }

    pub fn binding(&self) -> Option<BufferBinding> {
        self.binding
    }
}

/// Confirmed host mutation; persistence and language synchronization remain separate effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChange {
    pub buffer_id: AgentBufferId,
    pub path: PathBuf,
    pub revision: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditorError(String);

impl AgentEditorError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for AgentEditorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AgentEditorError {}

/// High-level editor capabilities exposed to prepared agent tools.
///
/// Editor documents, views, history, construction, and save policy remain adapter details.
pub trait AgentHost {
    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<AgentChange, AgentEditorError>;

    fn create_text_file(
        &mut self,
        request: CreateTextFile,
    ) -> Result<AgentChange, AgentEditorError>;
}
