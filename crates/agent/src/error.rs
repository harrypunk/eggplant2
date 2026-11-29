use std::time::Duration;

/// Provider-neutral failure category with transport metadata preserved at the core boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentErrorKind {
    Configuration,
    Transport,
    Http { status: u16 },
    IncompleteStream,
    InvalidResponse,
    Provider,
}

/// UI-safe provider error with structured data available to retry policies.
///
/// Display text is intended for users; retry decisions must use the structured fields or
/// an injected provider-specific classifier rather than parsing this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentError {
    kind: AgentErrorKind,
    message: String,
    provider_code: Option<String>,
    retry_hint: Option<bool>,
    retry_after: Option<Duration>,
}

impl AgentError {
    pub fn new(kind: AgentErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            provider_code: None,
            retry_hint: None,
            retry_after: None,
        }
    }

    pub fn configuration(message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::Configuration, message)
    }

    pub fn transport(message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::Transport, message)
    }

    pub fn http(status: u16, message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::Http { status }, message)
    }

    pub fn incomplete_stream(message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::IncompleteStream, message)
    }

    pub fn invalid_response(message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::InvalidResponse, message)
    }

    pub fn provider(message: impl Into<String>) -> Self {
        Self::new(AgentErrorKind::Provider, message)
    }

    pub fn with_provider_code(mut self, code: impl Into<String>) -> Self {
        self.provider_code = Some(code.into());
        self
    }

    pub fn with_retry_hint(mut self, retryable: Option<bool>) -> Self {
        self.retry_hint = retryable;
        self
    }

    pub fn with_retry_after(mut self, delay: Option<Duration>) -> Self {
        self.retry_after = delay;
        self
    }

    pub fn kind(&self) -> AgentErrorKind {
        self.kind
    }

    pub fn provider_code(&self) -> Option<&str> {
        self.provider_code.as_deref()
    }

    pub fn retry_hint(&self) -> Option<bool> {
        self.retry_hint
    }

    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    pub fn into_message(self) -> String {
        self.message
    }
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AgentError {}
