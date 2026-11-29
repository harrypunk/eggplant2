use std::{cell::RefCell, collections::VecDeque, sync::Arc};

use editor::{BufferId, EditorChange, ExactTextReplacement};
use eggplant_agent::{
    AgentContinuation, AgentEvent, AgentEventSink, AgentProvider, AgentRequest, AgentStreamFuture,
    RunStatus, ToolCall,
};

use super::*;
use crate::{AgentEditorError, CreateTextFile, WorkspaceTextReplacement};

#[derive(Debug)]
struct TestProvider;

impl AgentProvider for TestProvider {
    fn stream<'a>(
        &'a self,
        _request: AgentRequest,
        _on_event: AgentEventSink<'a>,
    ) -> AgentStreamFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Debug)]
struct TestHost {
    edit: bool,
}

impl TestHost {
    fn change(&self, path: &std::path::Path) -> Result<EditorChange, AgentEditorError> {
        if self.edit {
            Ok(EditorChange {
                buffer_id: BufferId::from_raw(1),
                path: path.to_path_buf(),
                revision: 2,
            })
        } else {
            Err(AgentEditorError::new("unused host"))
        }
    }
}

impl AgentHost for TestHost {
    fn replace_exact_text(
        &mut self,
        request: ExactTextReplacement<'_>,
    ) -> Result<EditorChange, AgentEditorError> {
        self.change(request.path)
    }

    fn replace_workspace_text(
        &mut self,
        request: WorkspaceTextReplacement,
    ) -> Result<EditorChange, AgentEditorError> {
        self.change(request.path())
    }

    fn create_text_file(
        &mut self,
        _request: CreateTextFile,
    ) -> Result<EditorChange, AgentEditorError> {
        Err(AgentEditorError::new("unused host"))
    }
}

struct TestContext {
    runtime: AgentRuntime,
    contexts: RefCell<VecDeque<ToolContext>>,
    host: TestHost,
}

impl TestContext {
    fn new(runtime: AgentRuntime, contexts: Vec<ToolContext>, edit: bool) -> Self {
        Self {
            runtime,
            contexts: RefCell::new(contexts.into()),
            host: TestHost { edit },
        }
    }
}

impl ToolExecutionContext for TestContext {
    fn runtime(&self) -> &AgentRuntime {
        &self.runtime
    }

    fn runtime_mut(&mut self) -> &mut AgentRuntime {
        &mut self.runtime
    }

    fn tool_context(&self) -> Option<ToolContext> {
        self.contexts.borrow_mut().pop_front()
    }

    fn host(&mut self) -> &mut dyn AgentHost {
        &mut self.host
    }
}

fn call(name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall {
        id: "call-1".to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
    }
}

fn suspend(runtime: &mut AgentRuntime, call: &ToolCall) -> RunId {
    let run_id = runtime.begin("question".to_string(), None, 1).unwrap().id;
    runtime.apply_event(run_id, AgentEvent::ToolCalls(vec![call.clone()]));
    runtime.apply_event(
        run_id,
        AgentEvent::MainThreadToolRequested {
            call: call.clone(),
            continuation: AgentContinuation {
                step: 1,
                history: Vec::new(),
                tool_calls: 1,
                tool_output: 0,
            },
        },
    );
    run_id
}

#[test]
fn missing_provider_fails_a_pending_run_instead_of_stalling() {
    let mut runtime = AgentRuntime::default();
    let call = call("read", serde_json::json!({"path": "main.rs"}));
    let run_id = suspend(&mut runtime, &call);
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(
        result,
        ToolExecutionResult::Failed { change: None }
    ));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Failed("agent provider is no longer available".to_string())
    );
}

#[test]
fn fresh_context_failure_preserves_the_applied_edit() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.rs"), "before").unwrap();
    let call = call(
        "write",
        serde_json::json!({
            "path": "main.rs",
            "old_text": "before",
            "new_text": "after",
        }),
    );
    let mut runtime = AgentRuntime::default();
    runtime.set_provider(Arc::new(TestProvider));
    let run_id = suspend(&mut runtime, &call);
    let snapshot = ToolContext {
        root: directory.path().to_path_buf(),
        buffers: Vec::new(),
    };
    let mut context = TestContext::new(runtime, vec![snapshot], true);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    match result {
        ToolExecutionResult::Failed {
            change: Some(change),
        } => {
            assert_eq!(change.buffer_id, BufferId::from_raw(1));
            assert_eq!(change.revision, 2);
        }
        _ => panic!("edit outcome must survive the resume failure"),
    }
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Failed("fresh tool context is unavailable after tool execution".to_string())
    );
}

#[test]
fn stale_or_duplicate_handoff_is_explicitly_ignored() {
    let mut runtime = AgentRuntime::default();
    let run_id = runtime.begin("question".to_string(), None, 1).unwrap().id;
    let call = call("read", serde_json::json!({"path": "main.rs"}));
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(result, ToolExecutionResult::Ignored));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Waiting
    );
}

#[test]
fn invalid_round_fails_the_active_run() {
    let mut runtime = AgentRuntime::default();
    let mut call = call("read", serde_json::json!({"path": "main.rs"}));
    call.id.clear();
    let run_id = suspend(&mut runtime, &call);
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(
        result,
        ToolExecutionResult::Failed { change: None }
    ));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Failed("provider emitted an invalid tool call".to_string())
    );
}

#[test]
fn missing_continuation_fails_the_active_run() {
    let mut runtime = AgentRuntime::default();
    runtime.set_provider(Arc::new(TestProvider));
    let call = call("read", serde_json::json!({"path": "main.rs"}));
    let run_id = runtime.begin("question".to_string(), None, 1).unwrap().id;
    runtime.apply_event(run_id, AgentEvent::ToolCalls(vec![call.clone()]));
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(
        result,
        ToolExecutionResult::Failed { change: None }
    ));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Failed("agent tool continuation is unavailable".to_string())
    );
}

#[test]
fn missing_initial_context_fails_the_active_run() {
    let mut runtime = AgentRuntime::default();
    runtime.set_provider(Arc::new(TestProvider));
    let call = call("read", serde_json::json!({"path": "main.rs"}));
    let run_id = suspend(&mut runtime, &call);
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(
        result,
        ToolExecutionResult::Failed { change: None }
    ));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Failed("agent tool context is unavailable".to_string())
    );
}

#[test]
fn cancelled_handoff_is_ignored_without_host_execution() {
    let mut runtime = AgentRuntime::default();
    let call = call("read", serde_json::json!({"path": "main.rs"}));
    let run_id = suspend(&mut runtime, &call);
    runtime.session_mut().cancel();
    let mut context = TestContext::new(runtime, Vec::new(), false);

    let result = ToolExecutor::new(
        &mut context,
        Arc::new(ToolRegistry::standard()),
        run_id,
        call,
    )
    .execute();

    assert!(matches!(result, ToolExecutionResult::Ignored));
    assert_eq!(
        context.runtime.session().run().unwrap().status,
        RunStatus::Cancelled
    );
}
