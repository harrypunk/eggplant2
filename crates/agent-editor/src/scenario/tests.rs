use std::{future::Future, pin::Pin, sync::Arc};

use eggplant_agent::{AgentError, AgentEvent, AgentProvider, AgentRequest, RunStatus, ToolCall};

use super::*;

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
