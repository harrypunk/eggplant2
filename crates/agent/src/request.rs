use crate::{CancellationToken, ProviderMessage, ThinkingId};

/// Provider-neutral behavior expected from an interactive coding agent.
pub const DEFAULT_AGENT_INSTRUCTIONS: &str = concat!(
    "You are Eggplant, an AI coding agent working in the user's workspace. ",
    "Requests to create, fix, update, or modify workspace files are execution tasks, not requests for demonstrations: use the available tools instead of merely providing code to copy. ",
    "Inspect relevant files before editing. ",
    "When a tool description says it must be the only call in a round, call it alone and wait for its result before using another tool. ",
    "For explanation-only questions, answer directly without unnecessary tool calls. ",
    "Never narrate tool calls, failures, or results that did not occur. ",
    "Before claiming a workspace change, confirm a successful mutation tool result. If no mutation succeeds, explicitly state that no files were changed."
);

#[derive(Debug, Clone)]
pub struct AgentRequest {
    /// Provider-neutral system instructions for this request.
    pub instructions: String,
    /// Current user prompt for a new run; empty for a complete-history follow-up.
    pub prompt: String,
    /// Prior turns for a new prompt, or complete history for a follow-up.
    pub history: Vec<ProviderMessage>,
    pub cancellation: CancellationToken,
    /// Whether provider tool declarations are allowed for this request.
    pub allow_tools: bool,
    /// Provider-specific reasoning option; absent preserves the provider default.
    pub thinking_id: Option<ThinkingId>,
}

impl AgentRequest {
    pub fn new(prompt: String, cancellation: CancellationToken) -> Self {
        Self {
            instructions: DEFAULT_AGENT_INSTRUCTIONS.to_string(),
            prompt,
            history: Vec::new(),
            cancellation,
            thinking_id: None,
            allow_tools: true,
        }
    }

    pub fn follow_up(history: Vec<ProviderMessage>, cancellation: CancellationToken) -> Self {
        Self {
            instructions: DEFAULT_AGENT_INSTRUCTIONS.to_string(),
            prompt: String::new(),
            history,
            cancellation,
            thinking_id: None,
            allow_tools: true,
        }
    }

    pub fn with_prior_history(mut self, history: Vec<ProviderMessage>) -> Self {
        self.history = history;
        self
    }

    pub fn with_thinking_id(mut self, id: ThinkingId) -> Self {
        self.thinking_id = Some(id);
        self
    }

    pub fn without_tools(mut self) -> Self {
        self.allow_tools = false;
        self
    }

    pub fn with_instructions(mut self, instructions: String) -> Self {
        self.instructions = instructions;
        self
    }
}
