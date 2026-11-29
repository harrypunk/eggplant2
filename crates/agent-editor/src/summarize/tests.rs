use std::{collections::VecDeque, future::Future, pin::Pin, sync::Mutex};

use eggplant_agent::{RunId, ToolCall, ToolResult, ToolResultStatus};

use super::*;

#[derive(Debug)]
struct Script {
    events: Vec<AgentEvent>,
    result: Result<(), AgentError>,
}

#[derive(Debug)]
struct SummaryProvider {
    scripts: Mutex<VecDeque<Script>>,
    requests: Arc<Mutex<Vec<AgentRequest>>>,
}

impl SummaryProvider {
    fn new(scripts: Vec<Script>) -> Self {
        Self {
            scripts: Mutex::new(scripts.into()),
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl AgentProvider for SummaryProvider {
    fn stream<'a>(
        &'a self,
        request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
        self.requests.lock().unwrap().push(request);
        Box::pin(async move {
            let script = self.scripts.lock().unwrap().pop_front().unwrap();
            script.events.into_iter().for_each(&mut on_event);
            script.result
        })
    }
}

fn successful_summary(text: &str) -> Script {
    Script {
        events: vec![
            AgentEvent::TextDelta(text.to_string()),
            AgentEvent::Complete,
        ],
        result: Ok(()),
    }
}

fn turn() -> ConversationTurn {
    ConversationTurn {
        run_id: RunId(1),
        user: "fix main.rs".to_string(),
        answer: "fixed".to_string(),
        tool_calls: vec![ToolCall {
            id: "edit-1".to_string(),
            name: "edit".to_string(),
            arguments: "{}".to_string(),
        }],
        tool_results: vec![ToolResult {
            call_id: "edit-1".to_string(),
            status: ToolResultStatus::Success,
            content: "edited main.rs".to_string(),
            truncated: false,
        }],
    }
}

fn summarizer(provider: &Arc<SummaryProvider>) -> ConversationSummarizer {
    ConversationSummarizer::new(
        provider.clone(),
        Arc::new(RetryExecutor::new(
            eggplant_agent::RetryPolicy {
                base_delay: std::time::Duration::ZERO,
                max_delay: std::time::Duration::ZERO,
                ..eggplant_agent::RetryPolicy::default()
            },
            Arc::new(ImmediateWaiter),
        )),
    )
}

#[derive(Debug)]
struct ImmediateWaiter;

impl eggplant_agent::RetryWaiter for ImmediateWaiter {
    fn wait(
        &self,
        _delay: std::time::Duration,
        _cancellation: CancellationToken,
    ) -> eggplant_agent::RetryWaitFuture<'_> {
        Box::pin(async { eggplant_agent::RetryWaitOutcome::Elapsed })
    }
}

#[tokio::test]
async fn summary_serializes_tool_evidence_and_disables_provider_tools() {
    let provider = Arc::new(SummaryProvider::new(vec![successful_summary("summary")]));
    let mut request = SummaryRequest::new(vec![turn()], CancellationToken::default());
    request.previous_summary = Some("earlier".to_string());
    request.instructions = Some("preserve the edit".to_string());

    let summary = summarizer(&provider).summarize(request).await.unwrap();

    assert_eq!(summary.text, "summary");
    let requests = provider.requests.lock().unwrap();
    let request = &requests[0];
    assert!(!request.allow_tools);
    assert!(request.instructions.contains("Do not continue"));
    assert!(request.prompt.contains("fix main.rs"));
    assert!(request.prompt.contains("edit({})"));
    assert!(request.prompt.contains("edited main.rs"));
    assert!(request.prompt.contains("<previous-summary>\nearlier"));
    assert!(request.prompt.contains("preserve the edit"));
}

#[tokio::test]
async fn summarization_rejects_tool_calls() {
    let provider = Arc::new(SummaryProvider::new(vec![Script {
        events: vec![AgentEvent::ToolCalls(Vec::new()), AgentEvent::Complete],
        result: Ok(()),
    }]));

    let error = summarizer(&provider)
        .summarize(SummaryRequest::new(
            vec![turn()],
            CancellationToken::default(),
        ))
        .await
        .unwrap_err();

    assert_eq!(error, SummaryError::ToolCall);
}

#[tokio::test]
async fn retry_does_not_append_partial_summary_output() {
    let provider = Arc::new(SummaryProvider::new(vec![
        Script {
            events: vec![AgentEvent::TextDelta("partial".to_string())],
            result: Err(AgentError::transport("temporary")),
        },
        successful_summary("complete"),
    ]));

    let summary = summarizer(&provider)
        .summarize(SummaryRequest::new(
            vec![turn()],
            CancellationToken::default(),
        ))
        .await
        .unwrap();

    assert_eq!(summary.text, "complete");
    assert_eq!(summary.retries.len(), 1);
}

#[tokio::test]
async fn cancelled_summary_never_contacts_the_provider() {
    let provider = Arc::new(SummaryProvider::new(Vec::new()));
    let request = SummaryRequest::new(vec![turn()], CancellationToken::default());
    request.cancellation.cancel();

    let error = summarizer(&provider).summarize(request).await.unwrap_err();

    assert_eq!(error, SummaryError::Cancelled);
    assert!(provider.requests.lock().unwrap().is_empty());
}
