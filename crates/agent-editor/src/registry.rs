use std::{collections::BTreeMap, fmt, sync::Arc};

use eggplant_agent::{ToolCall, ToolConcurrency, ToolDescriptor, ToolId, ToolResult};

use super::{
    AgentChange, GrepTool, ReadTool, ShellTool, ToolContext, ToolRoundError, host::AgentHost,
};

#[derive(Debug)]
pub struct ToolOutcome {
    pub result: ToolResult,
    pub change: Option<AgentChange>,
}

impl ToolOutcome {
    pub fn immediate(result: ToolResult) -> Self {
        Self {
            result,
            change: None,
        }
    }

    pub fn edited(result: ToolResult, change: AgentChange) -> Self {
        Self {
            result,
            change: Some(change),
        }
    }
}

#[derive(Debug)]
pub enum PreparedTool {
    Immediate(ToolResult),
    MainThread(Box<dyn MainThreadTool>),
}

pub trait MainThreadTool: std::fmt::Debug + Send {
    fn execute(self: Box<Self>, host: &mut dyn AgentHost) -> ToolOutcome;
}

pub trait AgentTool: std::fmt::Debug + Send + Sync {
    fn descriptor(&self) -> &ToolDescriptor;

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult>;

    fn prepare_with_cancellation(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        _cancellation: eggplant_agent::CancellationToken,
    ) -> Result<PreparedTool, ToolResult> {
        self.prepare(call, context)
    }
}

impl<T: super::ImmediateTool> AgentTool for T {
    fn descriptor(&self) -> &ToolDescriptor {
        super::ImmediateTool::descriptor(self)
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        Ok(PreparedTool::Immediate(super::ImmediateTool::execute(
            self, call, context,
        )))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRegistryError(String);

impl ToolRegistryError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ToolRegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ToolRegistryError {}

#[derive(Debug)]
pub struct ToolRegistry {
    tools: BTreeMap<ToolId, Arc<dyn AgentTool>>,
    max_argument_bytes: usize,
}

impl ToolRegistry {
    pub fn new(
        tools: impl IntoIterator<Item = Arc<dyn AgentTool>>,
    ) -> Result<Self, ToolRegistryError> {
        let tools = tools
            .into_iter()
            .map(|tool| (tool.descriptor().id.clone(), tool))
            .collect::<Vec<_>>();
        let ids = tools
            .iter()
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>();
        if ids.len() != tools.len() {
            return Err(ToolRegistryError::new("duplicate agent tool ID"));
        }
        let valid = tools.iter().all(|(_, tool)| {
            let descriptor = tool.descriptor();
            !descriptor.id.as_str().is_empty() && !descriptor.description.trim().is_empty()
        });
        if !valid {
            return Err(ToolRegistryError::new(
                "agent tools require non-empty IDs and descriptions",
            ));
        }
        Ok(Self {
            tools: tools.into_iter().collect(),
            max_argument_bytes: super::tools::MAX_ARGUMENT_BYTES,
        })
    }

    pub fn standard() -> Self {
        Self::new([
            Arc::new(ReadTool::new()) as Arc<dyn AgentTool>,
            Arc::new(GrepTool::new()) as Arc<dyn AgentTool>,
            Arc::new(ShellTool::new()) as Arc<dyn AgentTool>,
            Arc::new(super::write::ExactReplacement::new()) as Arc<dyn AgentTool>,
            Arc::new(super::write::FullFileWrite::new()) as Arc<dyn AgentTool>,
            Arc::new(super::create::FileCreation::new()) as Arc<dyn AgentTool>,
        ])
        .expect("built-in agent tools must have unique valid descriptors")
    }

    pub fn descriptors(&self) -> Vec<ToolDescriptor> {
        self.tools
            .values()
            .map(|tool| tool.descriptor().clone())
            .collect()
    }

    pub fn validate_round(&self, calls: &[ToolCall]) -> Result<(), ToolRoundError> {
        let call_ids = calls
            .iter()
            .map(|call| call.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let valid = call_ids.len() == calls.len()
            && calls.iter().all(|call| {
                !call.id.is_empty()
                    && !call.name.is_empty()
                    && call.arguments.len() <= self.max_argument_bytes
            });
        if !valid {
            return Err(ToolRoundError::InvalidCall);
        }
        let exclusive = calls.iter().any(|call| {
            self.tools
                .get(&ToolId::from(call.name.as_str()))
                .is_some_and(|tool| tool.descriptor().concurrency == ToolConcurrency::Exclusive)
        });
        if exclusive && calls.len() != 1 {
            return Err(ToolRoundError::ExclusiveBatch);
        }
        Ok(())
    }

    pub fn prepare(&self, call: &ToolCall, context: &ToolContext) -> PreparedTool {
        self.prepare_with_cancellation(call, context, eggplant_agent::CancellationToken::default())
    }

    pub fn prepare_with_cancellation(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        cancellation: eggplant_agent::CancellationToken,
    ) -> PreparedTool {
        if call.arguments.len() > self.max_argument_bytes {
            return PreparedTool::Immediate(super::tools::error(
                call,
                "tool arguments exceed the byte limit".to_string(),
            ));
        }
        self.tools
            .get(&ToolId::from(call.name.as_str()))
            .map_or_else(
                || {
                    PreparedTool::Immediate(super::tools::error(
                        call,
                        format!("unknown tool `{}`", call.name),
                    ))
                },
                |tool| match (
                    tool.prepare_with_cancellation(call, context, cancellation),
                    tool.descriptor().concurrency,
                ) {
                    (Ok(PreparedTool::MainThread(_)), ToolConcurrency::Shared) => {
                        PreparedTool::Immediate(super::tools::error(
                            call,
                            "main-thread tools must declare exclusive concurrency".to_string(),
                        ))
                    }
                    (Ok(prepared), _) => prepared,
                    (Err(result), _) => PreparedTool::Immediate(result),
                },
            )
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::standard()
    }
}

impl super::AgentToolRuntime for ToolRegistry {
    fn validate_round(&self, calls: &[ToolCall]) -> Result<(), ToolRoundError> {
        ToolRegistry::validate_round(self, calls)
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> super::ToolPreparation {
        match ToolRegistry::prepare(self, call, context) {
            PreparedTool::Immediate(result) => super::ToolPreparation::Immediate(result),
            PreparedTool::MainThread(_) => super::ToolPreparation::MainThread,
        }
    }

    fn prepare_with_cancellation(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        cancellation: eggplant_agent::CancellationToken,
    ) -> super::ToolPreparation {
        match ToolRegistry::prepare_with_cancellation(self, call, context, cancellation) {
            PreparedTool::Immediate(result) => super::ToolPreparation::Immediate(result),
            PreparedTool::MainThread(_) => super::ToolPreparation::MainThread,
        }
    }
}
