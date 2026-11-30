use std::time::Duration;

use super::*;

fn request(command: &str, milliseconds: u64) -> CommandRequest {
    CommandRequest::new(
        command,
        std::env::temp_dir(),
        Duration::from_millis(milliseconds),
    )
    .unwrap()
}

#[test]
fn output_and_nonzero_exit_are_preserved() {
    let result = LocalCommandExecutor::default()
        .execute(
            request("printf 'configuration warning'; exit 7", 1_000),
            CancellationToken::default(),
        )
        .unwrap();

    assert_eq!(result.outcome, CommandOutcome::Exit(7));
    assert_eq!(result.output, "configuration warning");
    assert!(!result.truncated);
}

#[test]
fn output_limit_is_explicit() {
    let result = LocalCommandExecutor::with_output_limit(4)
        .execute(
            request("printf 'abcdef'", 1_000),
            CancellationToken::default(),
        )
        .unwrap();

    assert_eq!(result.outcome, CommandOutcome::Exit(0));
    assert_eq!(result.output, "abcd");
    assert!(result.truncated);
}

#[test]
fn timeout_kills_process_group_without_waiting_for_children() {
    let started = Instant::now();
    let result = LocalCommandExecutor::default()
        .execute(
            request("sleep 5 & sleep 5", 50),
            CancellationToken::default(),
        )
        .unwrap();

    assert_eq!(result.outcome, CommandOutcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn cancellation_before_and_during_execution_is_explicit() {
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    let result = LocalCommandExecutor::default()
        .execute(request("sleep 5", 1_000), cancelled)
        .unwrap();
    assert_eq!(result.outcome, CommandOutcome::Cancelled);

    let cancellation = CancellationToken::default();
    let worker = cancellation.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        worker.cancel();
    });
    let started = Instant::now();
    let result = LocalCommandExecutor::default()
        .execute(request("sleep 5", 5_000), cancellation)
        .unwrap();
    assert_eq!(result.outcome, CommandOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn environment_is_allowlisted_and_secrets_are_not_forwarded() {
    let environment = execution_environment();

    assert!(
        environment
            .keys()
            .all(|name| ENVIRONMENT_ALLOWLIST.contains(&name.as_str()))
    );
    assert!(!environment.contains_key("EGGPLANT_AGENT_API_KEY"));
    assert!(!environment.contains_key("OPENAI_API_KEY"));
}

#[test]
fn missing_working_directory_is_a_spawn_error() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let request = CommandRequest::new("pwd", missing, Duration::from_secs(1)).unwrap();

    let error = LocalCommandExecutor::default()
        .execute(request, CancellationToken::default())
        .unwrap_err();

    assert!(matches!(error, CommandError::Spawn(_)));
}
