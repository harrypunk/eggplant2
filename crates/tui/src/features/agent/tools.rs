pub(crate) use eggplant_agent_editor::{BufferContext, ToolContext};

#[cfg(test)]
pub(crate) use eggplant_agent_editor::{MAX_FILE_BYTES, MAX_GREP_MATCHES};
#[cfg(test)]
pub(crate) use eggplant_agent_editor::{ReadTool, bound_result};

#[cfg(test)]
fn execute(call: &eggplant_agent::ToolCall, context: &ToolContext) -> eggplant_agent::ToolResult {
    use eggplant_agent_editor::PreparedTool;

    match super::registry::ToolRegistry::standard().prepare(call, context) {
        PreparedTool::Immediate(result) => result,
        PreparedTool::MainThread(_) => {
            panic!("read/grep test unexpectedly prepared a main-thread tool")
        }
    }
}

#[cfg(test)]
mod tests;
