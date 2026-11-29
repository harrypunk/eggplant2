use eggplant_agent::{ToolCall, ToolResult, ToolResultStatus};

use super::ToolContext;

const TRUNCATION_MARKER: &str = "\n[truncated]";

/// Worker-side tool decision needed by the agent round engine.
///
/// Main-thread mutation payloads remain behind this port; the engine never receives editor hosts.
pub enum ToolPreparation {
    Immediate(ToolResult),
    MainThread,
}

/// Consumer-sized tool capability required by provider rounds.
pub trait AgentToolRuntime: std::fmt::Debug + Send + Sync {
    fn validate_round(&self, calls: &[ToolCall]) -> Result<(), String>;
    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> ToolPreparation;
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

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    let boundary = (0..=max_bytes.min(text.len()))
        .rev()
        .find(|boundary| text.is_char_boundary(*boundary))
        .unwrap_or(0);
    text[..boundary].to_string()
}
