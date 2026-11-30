mod coverage;

use std::{future::Future, pin::Pin, sync::Arc};

use eggplant_agent::{AgentError, AgentEvent, AgentProvider, AgentRequest, RunStatus, ToolCall};

use super::*;

type Script = ScenarioRound;

fn tool(name: &str, arguments: serde_json::Value) -> AgentEvent {
    AgentEvent::ToolCalls(vec![ToolCall {
        id: format!("{name}-1"),
        name: name.to_string(),
        arguments: arguments.to_string(),
    }])
}

fn script(events: Vec<AgentEvent>) -> Script {
    Script::events(events)
}

fn final_answer() -> Script {
    script(vec![
        AgentEvent::TextDelta("done".to_string()),
        AgentEvent::Complete,
    ])
}

async fn run_script(root: PathBuf, scripts: Vec<Script>) -> Result<ScenarioReport, ScenarioError> {
    AgentScenario::new(root)?
        .run("scripted task", ScenarioScript::new(scripts).provider())
        .await
}

#[derive(Debug)]
struct ImmediateRetryWaiter;

impl eggplant_agent::RetryWaiter for ImmediateRetryWaiter {
    fn wait(
        &self,
        _delay: std::time::Duration,
        _cancellation: CancellationToken,
    ) -> eggplant_agent::RetryWaitFuture<'_> {
        Box::pin(async { eggplant_agent::RetryWaitOutcome::Elapsed })
    }
}

fn enable_immediate_retry(scenario: &mut AgentScenario) {
    scenario.set_retry_executor(Arc::new(eggplant_agent::RetryExecutor::new(
        eggplant_agent::RetryPolicy {
            base_delay: std::time::Duration::ZERO,
            max_delay: std::time::Duration::ZERO,
            ..eggplant_agent::RetryPolicy::default()
        },
        Arc::new(ImmediateRetryWaiter),
    )));
}

#[derive(Debug)]
struct CreateProvider {
    contacted: Arc<std::sync::atomic::AtomicUsize>,
}

impl AgentProvider for CreateProvider {
    fn stream<'a>(
        &'a self,
        request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
        Box::pin(async move {
            self.contacted
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if request.history.is_empty() {
                on_event(AgentEvent::ToolCalls(vec![ToolCall {
                    id: "create-1".to_string(),
                    name: "create".to_string(),
                    arguments: r#"{"path":"created.txt","content":"created"}"#.to_string(),
                }]));
                on_event(AgentEvent::Complete);
            } else {
                on_event(AgentEvent::TextDelta("created".to_string()));
                on_event(AgentEvent::Complete);
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn scenario_executes_and_saves_a_real_workspace_creation() {
    let directory = tempfile::tempdir().unwrap();
    let contacted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();

    let report = scenario
        .run(
            "create a file",
            Arc::new(CreateProvider {
                contacted: contacted.clone(),
            }),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    assert_eq!(report.tool_events.len(), 1);
    assert_eq!(report.changes.len(), 1);
    assert!(report.warnings.is_empty());
    assert_eq!(contacted.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(
        std::fs::read_to_string(directory.path().join("created.txt")).unwrap(),
        "created"
    );
}

#[tokio::test]
async fn cancelled_scenario_never_contacts_the_provider() {
    let directory = tempfile::tempdir().unwrap();
    let contacted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();
    scenario.cancellation_token().cancel();

    let report = scenario
        .run(
            "do not contact",
            Arc::new(CreateProvider {
                contacted: contacted.clone(),
            }),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Cancelled);
    assert_eq!(contacted.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[tokio::test]
async fn public_script_runs_mock_package_build_and_preserves_warning_output() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("package.json"),
        r#"{"scripts":{"build":"printf 'partialPrefetching warning'"}}"#,
    )
    .unwrap();
    let scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();

    let report = scenario
        .run(
            "verify the mock package build",
            ScenarioScript::new(vec![
                ScenarioRound::tool_call(ToolCall {
                    id: "bash-1".to_string(),
                    name: "bash".to_string(),
                    arguments: serde_json::json!({"command":"printf 'partialPrefetching warning'"})
                        .to_string(),
                }),
                ScenarioRound::answer("warning confirmed"),
            ])
            .provider(),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    let result = report.tool_events[0].result().unwrap();
    assert_eq!(result.status, eggplant_agent::ToolResultStatus::Success);
    assert_eq!(result.content, "partialPrefetching warning");
}

#[tokio::test]
async fn public_script_preserves_nonzero_build_output() {
    let directory = tempfile::tempdir().unwrap();
    let scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();

    let report = scenario
        .run(
            "verify a failing build",
            ScenarioScript::new(vec![
                ScenarioRound::tool_call(ToolCall {
                    id: "bash-1".to_string(),
                    name: "bash".to_string(),
                    arguments:
                        serde_json::json!({"command":"printf 'configuration warning'; exit 7"})
                            .to_string(),
                }),
                ScenarioRound::answer("build failed with output"),
            ])
            .provider(),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    let result = report.tool_events[0].result().unwrap();
    assert_eq!(result.status, eggplant_agent::ToolResultStatus::Error);
    assert!(result.content.contains("configuration warning"));
    assert!(result.content.contains("code 7"));
}

#[tokio::test]
async fn cancelled_build_does_not_resume_or_mutate() {
    let directory = tempfile::tempdir().unwrap();
    let scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();
    let cancellation = scenario.cancellation_token();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(30));
        cancellation.cancel();
    });

    let report = scenario
        .run(
            "cancel a slow build",
            ScenarioScript::new(vec![
                ScenarioRound::tool_call(ToolCall {
                    id: "bash-1".to_string(),
                    name: "bash".to_string(),
                    arguments: serde_json::json!({"command":"sleep 5"}).to_string(),
                }),
                ScenarioRound::answer("must not resume"),
            ])
            .provider(),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Cancelled);
    assert_eq!(
        report.tool_events[0].result().unwrap().status,
        eggplant_agent::ToolResultStatus::Cancelled
    );
    assert!(report.changes.is_empty());
    assert!(
        !report
            .events
            .iter()
            .any(|event| matches!(event, AgentEvent::TextDelta(text) if text == "must not resume"))
    );
}

#[tokio::test]
async fn public_script_drives_dependency_search_without_network() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("node_modules/next/dist/docs")).unwrap();
    std::fs::write(
        directory
            .path()
            .join("node_modules/next/dist/docs/prefetch.md"),
        "Set partialPrefetching explicitly to avoid a warning",
    )
    .unwrap();
    let mut scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();
    scenario.set_tool_registry(Arc::new(ToolRegistry::standard()));

    let report = scenario
        .run(
            "debug dependency configuration",
            ScenarioScript::new(vec![
                ScenarioRound::tool_call(ToolCall {
                    id: "grep-1".to_string(),
                    name: "grep".to_string(),
                    arguments: serde_json::json!({
                        "query":"partialPrefetching",
                        "path":"node_modules/next",
                        "glob":"**/*.md"
                    })
                    .to_string(),
                }),
                ScenarioRound::answer("found dependency guidance"),
            ])
            .provider(),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    let result = report.tool_events[0].result().unwrap();
    assert_eq!(result.status, eggplant_agent::ToolResultStatus::Success);
    assert!(result.content.contains("prefetch.md"));
    assert!(result.content.contains("Set partialPrefetching explicitly"));
}
