use std::{path::PathBuf, sync::Arc};

use editor::{BufferId, EditorChange, EditorSession};
use eggplant_agent::{
    AgentProvider, AgentRun as RunState, CancellationToken, ChatMessage, RetryExecutor, RunId,
    ToolEvent,
};

use crate::{
    AgentBufferId, AgentChange, AgentEditorError, AgentHost, AgentRun, AgentRuntime,
    CreateTextFile, EditorHost, RunProgress, ToolContext, ToolExecutionContext,
    ToolExecutionResult, ToolExecutor, ToolRegistry, WorkspaceTextReplacement,
};

mod script;
pub use script::{ScenarioRound, ScenarioScript};

const MAX_EVENTS: usize = 512;
const MAX_CHANGES: usize = 128;
const MAX_WARNINGS: usize = 16;
const MAX_WARNING_BYTES: usize = 2048;

/// Owned diagnostics from one headless scenario, with no terminal or backend types.
#[derive(Debug)]
pub struct ScenarioReport {
    pub run: Option<RunState>,
    pub messages: Vec<ChatMessage>,
    pub tool_events: Vec<ToolEvent>,
    pub events: Vec<eggplant_agent::AgentEvent>,
    pub changes: Vec<EditorChange>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioError(String);

impl std::fmt::Display for ScenarioError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ScenarioError {}

/// Minimal development/test consumer for the production agent/editor boundaries.
pub struct AgentScenario {
    root: PathBuf,
    editor: EditorSession,
    runtime: AgentRuntime,
    cancellation: CancellationToken,
    tools: Arc<ToolRegistry>,
    events: Vec<eggplant_agent::AgentEvent>,
    changes: Vec<EditorChange>,
    warnings: Vec<String>,
}

enum ScenarioAction {
    Tool(eggplant_agent::ToolCall),
    Continue,
}

impl AgentScenario {
    pub fn new(root: PathBuf) -> Result<Self, ScenarioError> {
        let root =
            std::fs::canonicalize(&root).map_err(|error| ScenarioError(error.to_string()))?;
        Ok(Self {
            root,
            editor: EditorSession::new(),
            runtime: AgentRuntime::default(),
            cancellation: CancellationToken::default(),
            tools: Arc::new(ToolRegistry::standard()),
            events: Vec::new(),
            changes: Vec::new(),
            warnings: Vec::new(),
        })
    }

    pub fn set_retry_executor(&mut self, retry: Arc<RetryExecutor>) {
        self.runtime.set_retry_executor(retry);
    }

    pub fn set_tool_registry(&mut self, tools: Arc<ToolRegistry>) {
        self.tools = tools;
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub async fn run(
        mut self,
        prompt: impl Into<String>,
        provider: Arc<dyn AgentProvider>,
    ) -> Result<ScenarioReport, ScenarioError> {
        let mut next = Some(self.start(prompt.into(), provider)?);
        if self.cancellation_token().is_cancelled() {
            self.runtime.session_mut().cancel();
            return Ok(self.report());
        }
        while let Some(run) = next {
            next = self.drive(run).await?;
        }
        Ok(self.report())
    }

    fn start(
        &mut self,
        prompt: String,
        provider: Arc<dyn AgentProvider>,
    ) -> Result<AgentRun, ScenarioError> {
        self.runtime.set_provider(provider.clone());
        let projection = self.runtime.context_projection_for(&prompt);
        let history_base = projection.history.len();
        let started = self
            .runtime
            .begin(prompt.clone(), None, 0)
            .ok_or_else(|| ScenarioError("scenario prompt was rejected".to_string()))?;
        self.runtime.record_context_projection(projection.clone());
        Ok(AgentRun {
            run_id: started.id,
            prompt,
            cancellation: self.cancellation.clone(),
            provider,
            tools: self.tools.clone(),
            context: self
                .tool_context()
                .ok_or_else(|| ScenarioError("scenario tool context is unavailable".to_string()))?,
            progress: RunProgress {
                history: projection.history,
                history_base,
                thinking_id: self.runtime.thinking_id(),
                ..RunProgress::default()
            },
            retry: self.runtime.retry_executor(),
        })
    }

    async fn drive(&mut self, run: AgentRun) -> Result<Option<AgentRun>, ScenarioError> {
        let run_id = run.run_id;
        let requested = collect_events(run)
            .await
            .into_iter()
            .find_map(|event| self.reduce_event(run_id, event));
        match requested {
            Some(ScenarioAction::Tool(call)) => self.execute(run_id, call).await,
            Some(ScenarioAction::Continue) => self.resume(run_id),
            None if self.cancellation.is_cancelled() && self.runtime.session().is_running() => {
                self.runtime.session_mut().cancel();
                Ok(None)
            }
            None if self.runtime.session().is_running() => Err(ScenarioError(format!(
                "run {} stalled without a tool handoff or terminal event",
                run_id.0
            ))),
            None => Ok(None),
        }
    }

    fn reduce_event(
        &mut self,
        run_id: RunId,
        event: eggplant_agent::AgentEvent,
    ) -> Option<ScenarioAction> {
        self.record_event(event.clone());
        match self.runtime.apply_event(run_id, event) {
            crate::AgentApplyOutcome::MainThreadToolRequested(call) => {
                Some(ScenarioAction::Tool(call))
            }
            crate::AgentApplyOutcome::ContinuationRequested => Some(ScenarioAction::Continue),
            crate::AgentApplyOutcome::None => None,
        }
    }

    fn resume(&mut self, run_id: RunId) -> Result<Option<AgentRun>, ScenarioError> {
        let continuation = self
            .runtime
            .take_suspension(run_id)
            .ok_or_else(|| ScenarioError("scenario continuation is unavailable".to_string()))?;
        let provider = self
            .runtime
            .provider()
            .ok_or_else(|| ScenarioError("scenario provider is unavailable".to_string()))?;
        let thinking_id = self.runtime.thinking_id();
        Ok(Some(AgentRun {
            run_id,
            prompt: String::new(),
            cancellation: self.cancellation.clone(),
            provider,
            tools: self.tools.clone(),
            context: self
                .tool_context()
                .ok_or_else(|| ScenarioError("scenario tool context is unavailable".to_string()))?,
            progress: RunProgress {
                thinking_id,
                ..RunProgress::from(continuation)
            },
            retry: self.runtime.retry_executor(),
        }))
    }

    async fn execute(
        &mut self,
        run_id: RunId,
        call: eggplant_agent::ToolCall,
    ) -> Result<Option<AgentRun>, ScenarioError> {
        match ToolExecutor::new(self, self.tools.clone(), run_id, call).execute() {
            ToolExecutionResult::Ignored => Ok(None),
            ToolExecutionResult::Completed(outcome) => {
                self.save_change(outcome.change).await;
                let mut resume = outcome.resume;
                resume.cancellation = self.cancellation.clone();
                Ok(Some(resume))
            }
            ToolExecutionResult::Failed { change } => {
                self.save_change(change).await;
                Ok(None)
            }
        }
    }

    async fn save_change(&mut self, change: Option<EditorChange>) {
        let Some(change) = change else {
            return;
        };
        self.record_change(change.clone());
        let id = change.buffer_id;
        if self.editor.is_modified(id) != Some(true) || self.editor.is_saving(id) {
            return;
        }
        match self.editor.save_buffer(id) {
            Ok(request) => {
                let completion = request.perform().await;
                if let Err(error) = self.editor.complete_save(completion) {
                    self.warn(error.to_string());
                }
            }
            Err(error) => self.warn(error.to_string()),
        }
    }

    fn report(self) -> ScenarioReport {
        ScenarioReport {
            run: self.runtime.session().run().cloned(),
            messages: self.runtime.session().messages().to_vec(),
            tool_events: self.runtime.session().tool_events().to_vec(),
            events: self.events,
            changes: self.changes,
            warnings: self.warnings,
        }
    }

    fn record_event(&mut self, event: eggplant_agent::AgentEvent) {
        push_bounded(&mut self.events, event, MAX_EVENTS);
    }

    fn record_change(&mut self, change: EditorChange) {
        push_bounded(&mut self.changes, change, MAX_CHANGES);
    }

    fn warn(&mut self, warning: String) {
        let warning = warning.chars().take(MAX_WARNING_BYTES).collect();
        push_bounded(&mut self.warnings, warning, MAX_WARNINGS);
    }
}

impl AgentScenario {
    fn buffer_context(&self, id: BufferId) -> Option<crate::BufferContext> {
        let path = self.editor.buffer_path(id)?.to_path_buf();
        let snapshot = self.editor.buffer_text_snapshot(id)?;
        path.starts_with(&self.root)
            .then_some(crate::BufferContext {
                buffer_id: AgentBufferId::from_raw(id.as_raw()),
                path,
                revision: snapshot.revision,
                text: snapshot.text,
            })
    }
}

impl ToolExecutionContext for AgentScenario {
    fn runtime(&self) -> &AgentRuntime {
        &self.runtime
    }

    fn runtime_mut(&mut self) -> &mut AgentRuntime {
        &mut self.runtime
    }

    fn tool_context(&self) -> Option<ToolContext> {
        let buffers = self
            .editor
            .file_buffer_ids()
            .into_iter()
            .filter_map(|id| self.buffer_context(id))
            .collect();
        Some(ToolContext {
            root: self.root.clone(),
            buffers,
        })
    }

    fn host(&mut self) -> &mut dyn AgentHost {
        self
    }
}

impl AgentHost for AgentScenario {
    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<AgentChange, AgentEditorError> {
        EditorHost::new(&mut self.editor).replace_workspace_text(request)
    }

    fn create_text_file(
        &mut self,
        request: CreateTextFile,
    ) -> Result<AgentChange, AgentEditorError> {
        EditorHost::new(&mut self.editor).create_text_file(request)
    }
}

async fn collect_events(run: AgentRun) -> Vec<eggplant_agent::AgentEvent> {
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let output = events.clone();
    run.drive(move |event| {
        output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    })
    .await;
    std::mem::take(
        &mut *events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

fn push_bounded<T>(values: &mut Vec<T>, value: T, limit: usize) {
    if values.len() == limit {
        values.remove(0);
    }
    values.push(value);
}

#[cfg(test)]
mod tests;
