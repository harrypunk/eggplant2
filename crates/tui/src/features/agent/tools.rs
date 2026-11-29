pub(crate) use app::agent::{
    BufferContext, GrepTool, MAX_ARGUMENT_BYTES, ReadTool, ToolContext, bound_result, display_path,
    error, parse_arguments, resolve, source_text,
};

#[cfg(test)]
pub(crate) use app::agent::{MAX_FILE_BYTES, MAX_GREP_MATCHES};

#[cfg(test)]
fn execute(call: &eggplant_agent::ToolCall, context: &ToolContext) -> eggplant_agent::ToolResult {
    use super::registry::PreparedTool;

    match super::registry::ToolRegistry::standard().prepare(call, context) {
        PreparedTool::Immediate(result) => result,
        PreparedTool::MainThread(_) => {
            panic!("read/grep test unexpectedly prepared a main-thread tool")
        }
    }
}

#[cfg(test)]
mod tests;
