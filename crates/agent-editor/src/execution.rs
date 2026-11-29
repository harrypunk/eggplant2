use std::sync::Arc;

use editor::EditorChange;
use eggplant_agent::{RunId, ToolCall};

use crate::{
    AgentHost, AgentRun, AgentRuntime, MAX_TOOL_OUTPUT, PreparedTool, RunProgress, ToolContext,
    ToolRegistry, bound_result,
};

/// Host capabilities required to execute one prepared main-thread tool.
pub trait ToolExecutionContext {
    fn runtime(&self) -> &AgentRuntime;
    fn runtime_mut(&mut self) -> &mut AgentRuntime;
    fn tool_context(&self) -> Option<ToolContext>;
    fn host(&mut self) -> &mut dyn AgentHost;
}

/// Owned successful handoff, before frontend-specific effects.
pub struct ToolExecutionOutcome {
    pub change: Option<EditorChange>,
    pub resume: AgentRun,
}

/// Explicit terminal state for every accepted main-thread handoff.
pub enum ToolExecutionResult {
    /// The run/call is stale, already completed, or cancelled; execute nothing.
    Ignored,
    Completed(Box<ToolExecutionOutcome>),
    Failed {
        change: Option<EditorChange>,
    },
}

struct ToolExecutionFailure {
    message: String,
    change: Option<EditorChange>,
}

impl ToolExecutionFailure {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            change: None,
        }
    }

    fn after_edit(mut self, change: Option<EditorChange>) -> Self {
        self.change = change;
        self
    }
}

/// Coordinates fresh main-thread execution and provider continuation without UI dependencies.
pub struct ToolExecutor<'a, C: ToolExecutionContext> {
    context: &'a mut C,
    registry: Arc<ToolRegistry>,
    run_id: RunId,
    call: ToolCall,
}

impl<'a, C: ToolExecutionContext> ToolExecutor<'a, C> {
    pub fn new(
        context: &'a mut C,
        registry: Arc<ToolRegistry>,
        run_id: RunId,
        call: ToolCall,
    ) -> Self {
        Self {
            context,
            registry,
            run_id,
            call,
        }
    }

    pub fn execute(mut self) -> ToolExecutionResult {
        if !self
            .context
            .runtime()
            .session()
            .tool_call_is_pending(self.run_id, &self.call.id)
        {
            return ToolExecutionResult::Ignored;
        }
        match self.execute_pending() {
            Ok(outcome) => ToolExecutionResult::Completed(Box::new(outcome)),
            Err(failure) => {
                self.context
                    .runtime_mut()
                    .session_mut()
                    .fail(self.run_id, failure.message);
                ToolExecutionResult::Failed {
                    change: failure.change,
                }
            }
        }
    }

    fn execute_pending(&mut self) -> Result<ToolExecutionOutcome, ToolExecutionFailure> {
        let context = &mut *self.context;
        let registry = self.registry.clone();
        let run_id = self.run_id;
        let call = self.call.clone();
        registry
            .validate_round(std::slice::from_ref(&call))
            .map_err(|error| ToolExecutionFailure::new(error.to_string()))?;
        let provider = context
            .runtime()
            .provider()
            .ok_or_else(|| ToolExecutionFailure::new("agent provider is no longer available"))?;
        let continuation = context
            .runtime_mut()
            .take_suspension(run_id)
            .ok_or_else(|| ToolExecutionFailure::new("agent tool continuation is unavailable"))?;
        let snapshot = context
            .tool_context()
            .ok_or_else(|| ToolExecutionFailure::new("agent tool context is unavailable"))?;
        let crate::ToolOutcome { result, change } = match registry.prepare(&call, &snapshot) {
            PreparedTool::Immediate(result) => crate::ToolOutcome::immediate(result),
            PreparedTool::MainThread(operation) => operation.execute(context.host()),
        };
        let change = change.map(|change| EditorChange {
            buffer_id: editor::BufferId::from_raw(change.buffer_id.as_raw()),
            path: change.path,
            revision: change.revision,
        });
        let result = bound_result(
            result,
            MAX_TOOL_OUTPUT.saturating_sub(continuation.tool_output),
        );
        let fresh_context = match context.tool_context() {
            Some(context) => context,
            None => {
                return Err(ToolExecutionFailure::new(
                    "fresh tool context is unavailable after tool execution",
                )
                .after_edit(change));
            }
        };
        context
            .runtime_mut()
            .session_mut()
            .complete_tool_call(run_id, result.clone());
        let cancellation = context.runtime_mut().begin_cancellation();
        let thinking_id = context.runtime().thinking_id();
        Ok(ToolExecutionOutcome {
            change,
            resume: AgentRun {
                run_id,
                prompt: String::new(),
                cancellation,
                provider,
                tools: registry,
                context: fresh_context,
                progress: RunProgress {
                    thinking_id,
                    ..RunProgress::from(continuation).with_results(vec![result])
                },
                retry: context.runtime().retry_executor(),
            },
        })
    }
}

#[cfg(test)]
mod tests;
