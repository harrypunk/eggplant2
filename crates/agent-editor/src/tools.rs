use std::{
    borrow::Cow,
    fmt,
    path::{Path, PathBuf},
};

use editor::read_text_file_bounded;
use eggplant_agent::{CancellationToken, ToolCall, ToolDescriptor, ToolResult, ToolResultStatus};
use serde::Deserialize;

use super::{BufferContext, ToolContext};

pub const MAX_ARGUMENT_BYTES: usize = 16 * 1024;
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub(crate) const MAX_OUTPUT: usize = 50 * 1024;
const TRUNCATION_MARKER: &str = "\n[truncated]";

/// Worker-side tool decision needed by the agent round engine.
///
/// Main-thread mutation payloads remain behind this port; the engine never receives editor hosts.
pub enum ToolPreparation {
    Immediate(ToolResult),
    MainThread,
}

/// Round-level validation failure with an explicit recovery policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRoundError {
    /// Malformed identities or arguments cannot be correlated safely.
    InvalidCall,
    /// Valid calls violated exclusive scheduling; return errors without executing mutations.
    ExclusiveBatch,
}

impl fmt::Display for ToolRoundError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidCall => "provider emitted an invalid tool call",
            Self::ExclusiveBatch => "exclusive tool must be the only tool call in its round",
        })
    }
}

impl std::error::Error for ToolRoundError {}

/// Consumer-sized tool capability required by provider rounds.
pub trait AgentToolRuntime: std::fmt::Debug + Send + Sync {
    fn validate_round(&self, calls: &[ToolCall]) -> Result<(), ToolRoundError>;
    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> ToolPreparation;
    fn prepare_with_cancellation(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        _cancellation: CancellationToken,
    ) -> ToolPreparation {
        self.prepare(call, context)
    }
}

/// A tool that completes without editor main-thread access.
pub trait ImmediateTool: std::fmt::Debug + Send + Sync {
    fn descriptor(&self) -> &ToolDescriptor;
    fn execute(&self, call: &ToolCall, context: &ToolContext) -> ToolResult;
}

pub struct SourceText<'a> {
    pub(crate) text: Cow<'a, str>,
    pub(crate) buffer: Option<&'a BufferContext>,
}

impl SourceText<'_> {
    pub fn text(&self) -> &str {
        &self.text
    }
}

pub fn parse_arguments<T: for<'de> Deserialize<'de>>(
    call: &ToolCall,
    name: &str,
) -> Result<T, ToolResult> {
    serde_json::from_str(&call.arguments).map_err(|_| {
        error(
            call,
            format!("{name} arguments do not match the tool schema"),
        )
    })
}

pub fn resolve(root: &Path, input: &str) -> Result<PathBuf, String> {
    (!input.is_empty() && !Path::new(input).is_absolute())
        .then_some(())
        .ok_or_else(|| "path must be workspace-relative".to_string())?;
    let root = std::fs::canonicalize(root).map_err(|error| error.to_string())?;
    let path = std::fs::canonicalize(root.join(input)).map_err(|error| error.to_string())?;
    path.starts_with(&root)
        .then_some(path)
        .ok_or_else(|| "path escapes the workspace".to_string())
}

pub fn source_text<'a>(path: &Path, context: &'a ToolContext) -> Result<SourceText<'a>, String> {
    source_text_with_limit(path, context, MAX_FILE_BYTES)
}

pub fn source_text_with_limit<'a>(
    path: &Path,
    context: &'a ToolContext,
    max_bytes: u64,
) -> Result<SourceText<'a>, String> {
    context
        .buffers
        .iter()
        .find(|buffer| buffer.path == path)
        .map(|buffer| {
            (buffer.text.len() as u64 <= max_bytes)
                .then_some(SourceText {
                    text: Cow::Borrowed(buffer.text.as_str()),
                    buffer: Some(buffer),
                })
                .ok_or_else(|| format!("text file exceeds the {max_bytes}-byte limit"))
        })
        .unwrap_or_else(|| {
            read_text_file_bounded(path, max_bytes)
                .map(|text| SourceText {
                    text: Cow::Owned(text),
                    buffer: None,
                })
                .map_err(|error| error.to_string())
        })
}

pub fn display_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

pub fn bound_result(result: ToolResult, max_bytes: usize) -> ToolResult {
    match result.content.len() <= max_bytes {
        true => result,
        false => truncate_result(result, max_bytes),
    }
}

pub fn truncate_result(result: ToolResult, max_bytes: usize) -> ToolResult {
    let marker = match max_bytes >= TRUNCATION_MARKER.len() {
        true => TRUNCATION_MARKER,
        false => "",
    };
    let content = truncate_utf8(&result.content, max_bytes - marker.len()) + marker;
    ToolResult {
        content,
        truncated: true,
        ..result
    }
}

pub fn error(call: &ToolCall, message: String) -> ToolResult {
    ToolResult {
        call_id: call.id.clone(),
        status: ToolResultStatus::Error,
        content: message.chars().take(512).collect(),
        truncated: false,
    }
}

pub(crate) fn success(call: &ToolCall, content: String, truncated: bool) -> ToolResult {
    let result = ToolResult {
        call_id: call.id.clone(),
        status: ToolResultStatus::Success,
        content,
        truncated: false,
    };
    match truncated {
        true => truncate_result(result, MAX_OUTPUT),
        false => result,
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    let boundary = (0..=max_bytes.min(text.len()))
        .rev()
        .find(|boundary| text.is_char_boundary(*boundary))
        .unwrap_or(0);
    text[..boundary].to_string()
}
