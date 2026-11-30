use crate::{RunId, ToolCall};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderMessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMessage {
    pub role: ProviderMessageRole,
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
}

impl ProviderMessage {
    pub fn system(content: String) -> Self {
        Self {
            role: ProviderMessageRole::System,
            content,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn user(content: String) -> Self {
        Self {
            role: ProviderMessageRole::User,
            content,
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant(content: String, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: ProviderMessageRole::Assistant,
            content,
            tool_calls,
            tool_call_id: None,
        }
    }

    pub fn tool(call_id: String, content: String) -> Self {
        Self {
            role: ProviderMessageRole::Tool,
            content,
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessagePart {
    Thinking(String),
    Answer(String),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub run_id: RunId,
    /// Answer text for assistant messages; original text for user messages.
    pub text: String,
    pub(crate) parts: Vec<MessagePart>,
    pub(crate) sequence: u64,
    pub(crate) part_sequences: Vec<u64>,
}

impl ChatMessage {
    pub fn parts(&self) -> &[MessagePart] {
        &self.parts
    }

    pub fn error(&self) -> Option<&str> {
        self.parts.iter().rev().find_map(|part| match part {
            MessagePart::Error(error) => Some(error.as_str()),
            _ => None,
        })
    }

    /// Rehydrate answer text and an optional failed-attempt diagnostic.
    pub fn restored_with_error(
        role: MessageRole,
        run_id: RunId,
        text: String,
        error: Option<String>,
    ) -> Self {
        let mut message = Self::restored(role, run_id, text);
        if let Some(error) = error {
            message.parts.push(MessagePart::Error(error));
            message.part_sequences.push(0);
        }
        message
    }

    /// Rehydrate answer-only display text without inventing reasoning content.
    pub fn restored(role: MessageRole, run_id: RunId, text: String) -> Self {
        let parts = match role {
            MessageRole::Assistant if !text.is_empty() => {
                vec![MessagePart::Answer(text.clone())]
            }
            MessageRole::User | MessageRole::Assistant => Vec::new(),
        };
        let part_sequences = vec![0; parts.len()];
        Self {
            role,
            run_id,
            text,
            parts,
            sequence: 0,
            part_sequences,
        }
    }
}
