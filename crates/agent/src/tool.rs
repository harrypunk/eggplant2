use crate::RunId;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ToolId(String);

impl ToolId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ToolId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for ToolId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolConcurrency {
    Shared,
    Exclusive,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolDescriptor {
    pub id: ToolId,
    pub description: String,
    pub parameters: serde_json::Value,
    pub concurrency: ToolConcurrency,
    /// Optional short purpose shown in the coding-agent system prompt.
    pub prompt_summary: Option<String>,
    /// Tool-owned usage guidance shown only when this tool is active.
    pub prompt_guidelines: Vec<String>,
}

impl ToolDescriptor {
    pub fn new(
        id: impl Into<ToolId>,
        description: impl Into<String>,
        parameters: serde_json::Value,
    ) -> Self {
        Self {
            id: id.into(),
            description: description.into(),
            parameters,
            concurrency: ToolConcurrency::Shared,
            prompt_summary: None,
            prompt_guidelines: Vec::new(),
        }
    }

    pub fn exclusive(mut self) -> Self {
        self.concurrency = ToolConcurrency::Exclusive;
        self
    }

    pub fn with_prompt(mut self, summary: impl Into<String>, guidelines: Vec<String>) -> Self {
        self.prompt_summary = Some(summary.into());
        self.prompt_guidelines = guidelines;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolResultStatus {
    Success,
    Error,
    Rejected,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub call_id: String,
    pub status: ToolResultStatus,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolExecutionState {
    Requested,
    Running,
    Completed(ToolResult),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolEvent {
    pub run_id: RunId,
    pub call_id: String,
    pub name: String,
    pub arguments: String,
    pub(crate) sequence: u64,
    state: ToolExecutionState,
}

impl ToolEvent {
    pub fn new(run_id: RunId, call: &ToolCall, sequence: u64) -> Self {
        Self {
            run_id,
            call_id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
            sequence,
            state: ToolExecutionState::Requested,
        }
    }

    pub fn restored(
        run_id: RunId,
        call_id: String,
        name: String,
        arguments: String,
        result: Option<ToolResult>,
    ) -> Self {
        Self {
            run_id,
            call_id,
            name,
            arguments,
            sequence: 0,
            state: result.map_or(ToolExecutionState::Requested, ToolExecutionState::Completed),
        }
    }

    pub fn state(&self) -> &ToolExecutionState {
        &self.state
    }

    pub fn result(&self) -> Option<&ToolResult> {
        match &self.state {
            ToolExecutionState::Completed(result) => Some(result),
            ToolExecutionState::Requested | ToolExecutionState::Running => None,
        }
    }

    pub(crate) fn start(&mut self) -> bool {
        match self.state {
            ToolExecutionState::Requested => {
                self.state = ToolExecutionState::Running;
                true
            }
            ToolExecutionState::Running | ToolExecutionState::Completed(_) => false,
        }
    }

    pub(crate) fn complete(&mut self, result: ToolResult) -> bool {
        match self.state {
            ToolExecutionState::Completed(_) => false,
            ToolExecutionState::Requested | ToolExecutionState::Running => {
                self.state = ToolExecutionState::Completed(result);
                true
            }
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        !matches!(self.state, ToolExecutionState::Completed(_))
    }
}
