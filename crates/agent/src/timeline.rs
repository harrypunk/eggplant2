use crate::{
    AgentSession, ChatMessage, CompactionSummary, MessagePart, MessageRole, RunId, ToolEvent,
};

/// One display-logical entry in chronological Agent history.
///
/// Entries borrow canonical session content. Tool state is updated in place rather than
/// duplicated into a second result message, and failed attempts retain their own content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTimelineEntry<'a> {
    User { run_id: RunId, text: &'a str },
    Thinking { run_id: RunId, text: &'a str },
    Answer { run_id: RunId, text: &'a str },
    Tool(&'a ToolEvent),
    Compaction(&'a CompactionSummary),
    Error { run_id: RunId, text: &'a str },
}

impl AgentTimelineEntry<'_> {
    fn run_id(self) -> Option<RunId> {
        match self {
            Self::User { run_id, .. }
            | Self::Thinking { run_id, .. }
            | Self::Answer { run_id, .. }
            | Self::Error { run_id, .. } => Some(run_id),
            Self::Tool(event) => Some(event.run_id),
            Self::Compaction(summary) => summary.first_kept_run,
        }
    }
}

/// Project canonical messages/parts/tools into one ordered flow without Ratatui or storage types.
pub fn agent_timeline(session: &AgentSession) -> Vec<AgentTimelineEntry<'_>> {
    let mut entries = session
        .messages()
        .iter()
        .flat_map(sequenced_message_entries)
        .chain(
            session
                .tool_events()
                .iter()
                .map(|event| SequencedTimelineEntry {
                    sequence: event.sequence,
                    entry: AgentTimelineEntry::Tool(event),
                }),
        )
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.sequence);
    let mut entries = entries
        .into_iter()
        .map(|entry| entry.entry)
        .collect::<Vec<_>>();
    if let Some(compaction) = session.compaction() {
        let index = compaction
            .first_kept_run
            .and_then(|first| {
                entries
                    .iter()
                    .position(|entry| entry.run_id().is_some_and(|run_id| run_id >= first))
            })
            .unwrap_or(entries.len());
        entries.insert(index, AgentTimelineEntry::Compaction(compaction));
    }
    entries
}

/// Internal sequencing carrier; public consumers receive only the borrowed logical entries.
struct SequencedTimelineEntry<'a> {
    sequence: u64,
    entry: AgentTimelineEntry<'a>,
}

fn sequenced_message_entries(message: &ChatMessage) -> Vec<SequencedTimelineEntry<'_>> {
    match message.role {
        MessageRole::User => vec![SequencedTimelineEntry {
            sequence: message.sequence,
            entry: AgentTimelineEntry::User {
                run_id: message.run_id,
                text: &message.text,
            },
        }],
        MessageRole::Assistant if message.parts().is_empty() && !message.text.is_empty() => {
            vec![SequencedTimelineEntry {
                sequence: message.sequence,
                entry: AgentTimelineEntry::Answer {
                    run_id: message.run_id,
                    text: &message.text,
                },
            }]
        }
        MessageRole::Assistant => message
            .parts()
            .iter()
            .zip(&message.part_sequences)
            .map(|(part, sequence)| {
                let entry = match part {
                    MessagePart::Thinking(text) => AgentTimelineEntry::Thinking {
                        run_id: message.run_id,
                        text,
                    },
                    MessagePart::Answer(text) => AgentTimelineEntry::Answer {
                        run_id: message.run_id,
                        text,
                    },
                    MessagePart::Error(text) => AgentTimelineEntry::Error {
                        run_id: message.run_id,
                        text,
                    },
                };
                SequencedTimelineEntry {
                    sequence: *sequence,
                    entry,
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
