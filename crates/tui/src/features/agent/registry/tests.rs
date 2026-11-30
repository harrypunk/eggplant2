use std::sync::Arc;

use eggplant_agent::{ToolCall, ToolConcurrency, ToolDescriptor, ToolResult, ToolResultStatus};
use eggplant_agent_editor::{AgentHost, ToolContext, ToolRoundError};

use super::*;

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: "{}".to_string(),
    }
}

#[derive(Debug)]
struct SharedMainThread {
    descriptor: ToolDescriptor,
}

impl SharedMainThread {
    fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "shared-main",
                "Invalid shared main-thread tool",
                serde_json::json!({"type": "object"}),
            ),
        }
    }
}

impl AgentTool for SharedMainThread {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(
        &self,
        _call: &ToolCall,
        _context: &ToolContext,
    ) -> Result<PreparedTool, ToolResult> {
        Ok(PreparedTool::MainThread(Box::new(UnusedMainThread)))
    }
}

#[derive(Debug)]
struct UnusedMainThread;

impl MainThreadTool for UnusedMainThread {
    fn execute(self: Box<Self>, _host: &mut dyn AgentHost) -> ToolOutcome {
        panic!("invalid shared main-thread tool must not execute")
    }
}

#[test]
fn standard_descriptors_drive_shared_and_exclusive_round_policy() {
    let registry = ToolRegistry::standard();
    let descriptors = registry.descriptors();
    let ids = descriptors
        .iter()
        .map(|descriptor| descriptor.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        ids,
        ["bash", "create", "edit", "grep", "read", "write"].into()
    );
    assert!(
        descriptors
            .iter()
            .filter(|descriptor| matches!(
                descriptor.id.as_str(),
                "write" | "edit" | "create" | "bash"
            ))
            .all(|descriptor| descriptor.concurrency == ToolConcurrency::Exclusive)
    );
    assert!(registry.validate_round(&[call("edit-1", "edit")]).is_ok());
    assert_eq!(
        registry.validate_round(&[call("read-1", "read"), call("edit-1", "edit")]),
        Err(ToolRoundError::ExclusiveBatch)
    );
    assert_eq!(
        registry.validate_round(&[call("same", "read"), call("same", "grep")]),
        Err(ToolRoundError::InvalidCall)
    );
}

#[test]
fn unknown_tools_are_results_and_duplicate_registration_is_rejected() {
    let registry = ToolRegistry::standard();
    let prepared = registry.prepare(&call("unknown-1", "shell"), &ToolContext::default());
    let PreparedTool::Immediate(result) = prepared else {
        panic!("unknown tool must not execute");
    };
    assert_eq!(result.status, ToolResultStatus::Error);

    let duplicate = ToolRegistry::new([
        Arc::new(super::super::tools::ReadTool::new()) as Arc<dyn AgentTool>,
        Arc::new(super::super::tools::ReadTool::new()) as Arc<dyn AgentTool>,
    ]);
    assert!(duplicate.is_err());
}

#[test]
fn shared_main_thread_tools_are_rejected_before_execution() {
    let registry =
        ToolRegistry::new([Arc::new(SharedMainThread::new()) as Arc<dyn AgentTool>]).unwrap();

    let prepared = registry.prepare(&call("shared-1", "shared-main"), &ToolContext::default());

    let PreparedTool::Immediate(result) = prepared else {
        panic!("invalid tool must return an error");
    };
    assert_eq!(result.status, ToolResultStatus::Error);
    assert!(result.content.contains("exclusive"));
}
