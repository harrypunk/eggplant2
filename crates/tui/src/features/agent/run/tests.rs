use std::{future::Future, pin::Pin, time::Duration};

use eggplant_agent::RunStatus;
use tokio::sync::Notify;

use super::*;
use crate::{data_object::Model, manager::message_manager::MessageManager};

#[derive(Debug)]
struct ControlledProvider {
    resume: Arc<Notify>,
}

impl AgentProvider for ControlledProvider {
    fn stream<'a>(
        &'a self,
        _request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> Pin<Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>> {
        Box::pin(async move {
            on_event(AgentEvent::TextDelta("hello".to_string()));
            self.resume.notified().await;
            on_event(AgentEvent::TextDelta(" world".to_string()));
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }
}

async fn receive(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<crate::data_object::Message>,
) -> crate::data_object::Message {
    tokio::time::timeout(Duration::from_secs(1), receiver.recv())
        .await
        .expect("provider event should arrive")
        .expect("provider channel should remain open")
}

#[test]
fn request_preserves_dynamic_thinking_id_through_tool_progress() {
    let progress = RunProgress {
        thinking_id: Some(eggplant_agent::ThinkingId::new("medium2026")),
        ..RunProgress::default()
    };

    let request = progress.request("question", CancellationToken::default());
    assert_eq!(
        request.thinking_id,
        Some(eggplant_agent::ThinkingId::new("medium2026"))
    );
    let progress = progress.with_results(Vec::new());
    assert_eq!(
        progress.thinking_id,
        Some(eggplant_agent::ThinkingId::new("medium2026"))
    );
}

#[test]
fn unterminated_round_fails_instead_of_completing() {
    let action = RunProgress::default().prepare(
        "question",
        ProviderRound::default(),
        Ok(()),
        false,
        &ToolRegistry::standard(),
    );

    match action {
        RoundAction::Stop(Some(AgentEvent::Failed(error))) => {
            assert_eq!(error, "provider stream ended before completion");
        }
        _ => panic!("unterminated provider stream must fail"),
    }
}

#[test]
fn unterminated_round_never_executes_queued_tool_calls() {
    let round = ProviderRound {
        text: "partial".to_string(),
        calls: vec![eggplant_agent::ToolCall {
            id: "read-1".to_string(),
            name: "read".to_string(),
            arguments: r#"{"path":"main.rs"}"#.to_string(),
        }],
        terminal: None,
        observed_event: false,
    };

    let action =
        RunProgress::default().prepare("question", round, Ok(()), false, &ToolRegistry::standard());

    assert!(matches!(
        action,
        RoundAction::Stop(Some(AgentEvent::Failed(error)))
            if error == "provider stream ended before completion"
    ));
}

#[test]
fn malformed_round_still_fails_before_tool_execution() {
    let call = eggplant_agent::ToolCall {
        id: "duplicate".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    };
    let round = ProviderRound {
        calls: vec![call.clone(), call],
        terminal: Some(RoundTerminal::Complete),
        observed_event: true,
        ..ProviderRound::default()
    };

    let action =
        RunProgress::default().prepare("question", round, Ok(()), false, &ToolRegistry::standard());

    assert!(matches!(
        action,
        RoundAction::Stop(Some(AgentEvent::Failed(error)))
            if error == "provider emitted an invalid tool call"
    ));
}

#[test]
fn prior_history_and_current_prompt_survive_the_first_tool_round() {
    let prior = vec![
        ProviderMessage::user("earlier question".to_string()),
        ProviderMessage::assistant("earlier answer".to_string(), Vec::new()),
    ];
    let progress = RunProgress {
        history: prior.clone(),
        ..RunProgress::default()
    };
    let initial = progress.request("current question", CancellationToken::default());
    assert_eq!(initial.prompt, "current question");
    assert_eq!(initial.history, prior);

    let call = eggplant_agent::ToolCall {
        id: "read-1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
    };
    let progress = progress
        .with_tool_round(
            "current question",
            "reading".to_string(),
            vec![call.clone()],
            &ToolRegistry::standard(),
        )
        .unwrap()
        .with_results(vec![ToolResult {
            call_id: call.id.clone(),
            status: ToolResultStatus::Success,
            content: "contents".to_string(),
            truncated: false,
        }]);
    let follow_up = progress.request("", CancellationToken::default());

    assert!(follow_up.prompt.is_empty());
    assert_eq!(
        follow_up.history,
        vec![
            ProviderMessage::user("earlier question".to_string()),
            ProviderMessage::assistant("earlier answer".to_string(), Vec::new()),
            ProviderMessage::user("current question".to_string()),
            ProviderMessage::assistant("reading".to_string(), vec![call]),
            ProviderMessage::tool("read-1".to_string(), "contents".to_string()),
        ]
    );
}

#[derive(Debug, Clone, Copy)]
enum FirstAttempt {
    HttpFailure,
    EmptyEof,
    PartialEof,
    FailureAfterText,
    InvalidAfterText,
}

#[derive(Debug)]
struct RetryProvider {
    first: FirstAttempt,
    attempts: Arc<std::sync::atomic::AtomicUsize>,
}

impl AgentProvider for RetryProvider {
    fn stream<'a>(
        &'a self,
        _request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> Pin<Box<dyn Future<Output = Result<(), AgentError>> + Send + 'a>> {
        Box::pin(async move {
            if self
                .attempts
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                == 0
            {
                match self.first {
                    FirstAttempt::HttpFailure => {
                        return Err(AgentError::http(503, "service unavailable"));
                    }
                    FirstAttempt::EmptyEof => return Ok(()),
                    FirstAttempt::PartialEof => {
                        on_event(AgentEvent::TextDelta("partial".to_string()));
                        return Ok(());
                    }
                    FirstAttempt::FailureAfterText => {
                        on_event(AgentEvent::TextDelta("partial".to_string()));
                        return Err(AgentError::transport("stream failed"));
                    }
                    FirstAttempt::InvalidAfterText => {
                        on_event(AgentEvent::TextDelta("partial".to_string()));
                        on_event(AgentEvent::AttemptFailed(AgentError::invalid_response(
                            "invalid response",
                        )));
                    }
                }
            }
            on_event(AgentEvent::TextDelta("recovered".to_string()));
            on_event(AgentEvent::Complete);
            Ok(())
        })
    }
}

async fn drive_retry(first: FirstAttempt) -> (Vec<AgentEvent>, usize) {
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let run = ProviderAgentRun {
        run_id: RunId(1),
        prompt: "question".to_string(),
        cancellation: CancellationToken::default(),
        provider: Arc::new(RetryProvider {
            first,
            attempts: attempts.clone(),
        }),
        tools: Arc::new(ToolRegistry::standard()),
        context: ToolContext::default(),
        progress: RunProgress::default(),
        retry: Arc::new(RetryExecutor::new(
            eggplant_agent::RetryPolicy {
                base_delay: Duration::ZERO,
                max_delay: Duration::ZERO,
                ..eggplant_agent::RetryPolicy::default()
            },
            Arc::new(super::super::retry::TokioRetryWaiter),
        )),
    };
    run.drive({
        let events = events.clone();
        move |event| events.lock().unwrap().push(event)
    })
    .await;
    let events = events.lock().unwrap().clone();
    (events, attempts.load(std::sync::atomic::Ordering::Relaxed))
}

#[tokio::test]
async fn retries_http_failure_before_any_provider_event() {
    let (events, attempts) = drive_retry(FirstAttempt::HttpFailure).await;

    assert_eq!(attempts, 2);
    assert_eq!(
        events,
        vec![
            AgentEvent::AttemptFailed(AgentError::http(503, "service unavailable")),
            AgentEvent::RetryScheduled(eggplant_agent::RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::ZERO,
            }),
            AgentEvent::TextDelta("recovered".to_string()),
            AgentEvent::Complete,
        ]
    );
}

#[tokio::test]
async fn retries_empty_stream_that_ends_before_completion() {
    let (events, attempts) = drive_retry(FirstAttempt::EmptyEof).await;

    assert_eq!(attempts, 2);
    assert_eq!(
        events,
        vec![
            AgentEvent::AttemptFailed(AgentError::incomplete_stream(
                "provider stream ended before completion"
            )),
            AgentEvent::RetryScheduled(eggplant_agent::RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::ZERO,
            }),
            AgentEvent::TextDelta("recovered".to_string()),
            AgentEvent::Complete,
        ]
    );
}

#[tokio::test]
async fn retries_transient_failure_after_partial_text() {
    let (events, attempts) = drive_retry(FirstAttempt::FailureAfterText).await;

    assert_eq!(attempts, 2);
    assert_eq!(
        events,
        vec![
            AgentEvent::TextDelta("partial".to_string()),
            AgentEvent::AttemptFailed(AgentError::transport("stream failed")),
            AgentEvent::RetryScheduled(eggplant_agent::RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::ZERO,
            }),
            AgentEvent::TextDelta("recovered".to_string()),
            AgentEvent::Complete,
        ]
    );
}

#[tokio::test]
async fn retries_partial_stream_that_ends_before_completion() {
    let (events, attempts) = drive_retry(FirstAttempt::PartialEof).await;

    assert_eq!(attempts, 2);
    assert_eq!(
        events,
        vec![
            AgentEvent::TextDelta("partial".to_string()),
            AgentEvent::AttemptFailed(AgentError::incomplete_stream(
                "provider stream ended before completion"
            )),
            AgentEvent::RetryScheduled(eggplant_agent::RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::ZERO,
            }),
            AgentEvent::TextDelta("recovered".to_string()),
            AgentEvent::Complete,
        ]
    );
}

#[tokio::test]
async fn nonretryable_typed_failure_after_partial_text_stops_immediately() {
    let (events, attempts) = drive_retry(FirstAttempt::InvalidAfterText).await;

    assert_eq!(attempts, 1);
    assert_eq!(
        events,
        vec![
            AgentEvent::TextDelta("partial".to_string()),
            AgentEvent::AttemptFailed(AgentError::invalid_response("invalid response")),
            AgentEvent::Failed("invalid response".to_string()),
        ]
    );
}

#[tokio::test]
async fn async_execution_publishes_text_before_the_run_completes() {
    let resume = Arc::new(Notify::new());
    let mut model = Model::default();
    let started = model
        .agent
        .runtime_mut()
        .begin("question".to_string(), None, 1)
        .unwrap();
    let cancellation = model.agent.runtime_mut().begin_cancellation();
    let run = ProviderAgentRun {
        run_id: started.id,
        prompt: "question".to_string(),
        cancellation,
        provider: Arc::new(ControlledProvider {
            resume: resume.clone(),
        }),
        tools: Arc::new(ToolRegistry::standard()),
        context: ToolContext::default(),
        progress: RunProgress::default(),
        retry: model.agent.runtime().retry_executor(),
    };
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    Box::new(run).execute(sender);
    let manager = MessageManager::default();

    manager.update(&mut model, receive(&mut receiver).await);
    assert_eq!(model.agent.session().messages()[1].text, "hello");
    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Streaming
    );
    assert!(receiver.try_recv().is_err());

    resume.notify_one();
    manager.update(&mut model, receive(&mut receiver).await);
    assert_eq!(model.agent.session().messages()[1].text, "hello world");
    manager.update(&mut model, receive(&mut receiver).await);
    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Complete
    );
}

#[tokio::test]
async fn hiding_the_dialog_does_not_fail_an_active_run() {
    let directory = tempfile::tempdir().unwrap();
    let mut model = crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
    crate::agent::dialog::open(&mut model);
    let resume = Arc::new(Notify::new());
    let started = model
        .agent
        .runtime_mut()
        .begin("question".to_string(), None, 1)
        .unwrap();
    let cancellation = model.agent.runtime_mut().begin_cancellation();
    let run = ProviderAgentRun {
        run_id: started.id,
        prompt: "question".to_string(),
        cancellation,
        provider: Arc::new(ControlledProvider {
            resume: resume.clone(),
        }),
        tools: Arc::new(ToolRegistry::standard()),
        context: ToolContext::default(),
        progress: RunProgress::default(),
        retry: model.agent.runtime().retry_executor(),
    };
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    Box::new(run).execute(sender);
    let manager = MessageManager::default();

    manager.update(&mut model, receive(&mut receiver).await);
    assert_eq!(model.agent.session().messages()[1].text, "hello");
    crate::agent::dialog::close(&mut model);
    assert!(!model.agent.dialog_open());
    crate::agent::panel::toggle_panel(&mut model);
    crate::agent::panel::toggle_panel(&mut model);
    assert_eq!(
        model.tools.visibility,
        crate::data_object::Visibility::Hidden
    );
    assert!(model.agent.session().is_running());

    resume.notify_one();
    manager.update(&mut model, receive(&mut receiver).await);
    manager.update(&mut model, receive(&mut receiver).await);

    assert_eq!(model.agent.session().messages()[1].text, "hello world");
    assert_eq!(
        model.agent.session().run().unwrap().status,
        RunStatus::Complete
    );
}
