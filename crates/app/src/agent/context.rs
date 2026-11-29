use std::path::PathBuf;

use editor::BufferTextSnapshot;

/// Owned snapshot of one open workspace buffer available to agent tools.
#[derive(Debug, Clone)]
pub struct BufferContext {
    pub path: PathBuf,
    pub snapshot: BufferTextSnapshot,
}

/// Owned editor/workspace input captured for one provider round.
#[derive(Debug, Clone, Default)]
pub struct ToolContext {
    pub root: PathBuf,
    pub buffers: Vec<BufferContext>,
}
