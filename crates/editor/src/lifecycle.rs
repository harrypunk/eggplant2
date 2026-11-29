use crate::BufferId;

/// Buffer-relative close groups; selection is independent of terminal and save effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseGroup {
    Others,
    Right,
    All,
}

impl CloseGroup {
    pub fn targets(self, buffers: &[BufferId], active: BufferId) -> Vec<BufferId> {
        match self {
            Self::All => buffers.to_vec(),
            Self::Others => buffers.iter().copied().filter(|id| *id != active).collect(),
            Self::Right => buffers
                .iter()
                .position(|id| *id == active)
                .map(|position| buffers[position + 1..].to_vec())
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferLifecycleState {
    pub modified: bool,
    pub saving: bool,
}

/// Required next operation; no terminal or editor mutation occurs while deciding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseDecision {
    Unavailable,
    Wait,
    Save(BufferId),
    Close(BufferId),
    CloseBuffers(Vec<BufferId>),
}

pub fn close_buffer(id: BufferId, modified: Option<bool>, saving: bool) -> CloseDecision {
    match (modified, saving) {
        (None, _) => CloseDecision::Unavailable,
        (_, true) => CloseDecision::Wait,
        (Some(true), false) => CloseDecision::Save(id),
        (Some(false), false) => CloseDecision::Close(id),
    }
}

pub fn close_buffers(
    targets: Vec<BufferId>,
    state: impl Fn(BufferId) -> BufferLifecycleState,
) -> CloseDecision {
    if targets.iter().copied().any(|id| state(id).saving) {
        return CloseDecision::Wait;
    }
    if let Some(id) = targets.iter().copied().find(|id| state(*id).modified) {
        return CloseDecision::Save(id);
    }
    CloseDecision::CloseBuffers(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_buffer_decisions_preserve_save_and_wait_precedence() {
        let id = BufferId::from_raw(1);
        assert_eq!(close_buffer(id, None, false), CloseDecision::Unavailable);
        assert_eq!(close_buffer(id, Some(true), true), CloseDecision::Wait);
        assert_eq!(close_buffer(id, Some(true), false), CloseDecision::Save(id));
        assert_eq!(
            close_buffer(id, Some(false), false),
            CloseDecision::Close(id)
        );
    }

    #[test]
    fn groups_select_targets_and_wait_before_saving() {
        let buffers = [1, 2, 3].map(BufferId::from_raw);
        let active = BufferId::from_raw(2);
        assert_eq!(CloseGroup::All.targets(&buffers, active), buffers);
        assert_eq!(
            CloseGroup::Others.targets(&buffers, active),
            [buffers[0], buffers[2]]
        );
        assert_eq!(CloseGroup::Right.targets(&buffers, active), [buffers[2]]);

        let targets = CloseGroup::All.targets(&buffers, active);
        let saving = |id| BufferLifecycleState {
            modified: id == buffers[0],
            saving: id == buffers[2],
        };
        assert_eq!(close_buffers(targets.clone(), saving), CloseDecision::Wait);
        let dirty = |id| BufferLifecycleState {
            modified: id == buffers[1],
            saving: false,
        };
        assert_eq!(
            close_buffers(targets.clone(), dirty),
            CloseDecision::Save(buffers[1])
        );
        let clean = |_| BufferLifecycleState {
            modified: false,
            saving: false,
        };
        assert_eq!(
            close_buffers(targets, clean),
            CloseDecision::CloseBuffers(buffers.to_vec())
        );
    }
}
