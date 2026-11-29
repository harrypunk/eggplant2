use std::{fmt, path::PathBuf};

/// Stable agent-facing buffer identity without exposing the editor's identity type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentBufferId(u64);

impl AgentBufferId {
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn as_raw(self) -> u64 {
        self.0
    }
}

impl fmt::Display for AgentBufferId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Point-in-time editor input captured when a run begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorContext {
    pub buffer: AgentBufferId,
    pub path: PathBuf,
    pub revision: i32,
    pub line: usize,
}

/// Owned snapshot of one open workspace buffer available to agent tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferContext {
    pub buffer_id: AgentBufferId,
    pub path: PathBuf,
    pub revision: i32,
    pub text: String,
}

/// Owned editor/workspace input captured for one provider round.
#[derive(Debug, Clone, Default)]
pub struct ToolContext {
    pub root: PathBuf,
    pub buffers: Vec<BufferContext>,
}
