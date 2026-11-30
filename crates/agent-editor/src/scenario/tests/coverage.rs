use super::*;

#[tokio::test]
async fn exact_full_and_empty_edits_use_the_safe_host_pipeline() {
    let cases = [
        (
            "edit",
            serde_json::json!({"path":"main.txt","old_text":"before","new_text":"after"}),
            "before",
            "after",
        ),
        (
            "write",
            serde_json::json!({"path":"main.txt","content":"replacement"}),
            "before",
            "replacement",
        ),
        (
            "edit",
            serde_json::json!({"path":"main.txt","old_text":"","new_text":"initialized"}),
            "",
            "initialized",
        ),
    ];

    for (name, arguments, initial, expected) in cases {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.txt"), initial).unwrap();
        let report = run_script(
            directory.path().to_path_buf(),
            vec![
                script(vec![tool(name, arguments), AgentEvent::Complete]),
                final_answer(),
            ],
        )
        .await
        .unwrap();

        assert_eq!(report.run.unwrap().status, RunStatus::Complete);
        assert_eq!(report.changes.len(), 1);
        assert!(report.warnings.is_empty());
        assert_eq!(
            std::fs::read_to_string(directory.path().join("main.txt")).unwrap(),
            expected
        );
    }
}

#[tokio::test]
async fn consecutive_mutations_execute_once_and_save_both_changes() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.txt"), "before").unwrap();
    let create = tool(
        "create",
        serde_json::json!({"path":"new.txt","content":"new"}),
    );
    let edit = tool(
        "edit",
        serde_json::json!({"path":"main.txt","old_text":"before","new_text":"after"}),
    );

    let report = run_script(
        directory.path().to_path_buf(),
        vec![
            script(vec![create, AgentEvent::Complete]),
            script(vec![edit, AgentEvent::Complete]),
            final_answer(),
        ],
    )
    .await
    .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    assert_eq!(report.tool_events.len(), 2);
    assert_eq!(report.changes.len(), 2);
    assert_eq!(
        std::fs::read_to_string(directory.path().join("new.txt")).unwrap(),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(directory.path().join("main.txt")).unwrap(),
        "after"
    );
}

#[tokio::test]
async fn transient_failure_after_partial_text_recovers_without_duplicate_content() {
    let directory = tempfile::tempdir().unwrap();
    let mut scenario = AgentScenario::new(directory.path().to_path_buf()).unwrap();
    enable_immediate_retry(&mut scenario);

    let report = scenario
        .run(
            "recover",
            ScenarioScript::new(vec![
                Script::failure(
                    vec![AgentEvent::TextDelta("partial".to_string())],
                    AgentError::transport("temporary"),
                ),
                final_answer(),
            ])
            .provider(),
        )
        .await
        .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    assert_eq!(report.messages.len(), 3);
    assert_eq!(report.messages[1].text, "partial");
    assert_eq!(report.messages[2].text, "done");
}

#[tokio::test]
async fn unrecovered_provider_failure_is_explicit() {
    let directory = tempfile::tempdir().unwrap();

    let report = run_script(
        directory.path().to_path_buf(),
        vec![Script::failure(
            vec![AgentEvent::TextDelta("partial".to_string())],
            AgentError::transport("failed"),
        )],
    )
    .await
    .unwrap();

    assert_eq!(
        report.run.unwrap().status,
        RunStatus::Failed("failed".to_string())
    );
    assert_eq!(report.messages[1].error(), Some("failed"));
}

#[tokio::test]
async fn events_after_terminal_completion_are_not_applied() {
    let directory = tempfile::tempdir().unwrap();

    let report = run_script(
        directory.path().to_path_buf(),
        vec![script(vec![
            AgentEvent::TextDelta("done".to_string()),
            AgentEvent::Complete,
            AgentEvent::TextDelta("stale".to_string()),
            tool(
                "create",
                serde_json::json!({"path":"stale.txt","content":"no"}),
            ),
        ])],
    )
    .await
    .unwrap();

    assert_eq!(report.run.unwrap().status, RunStatus::Complete);
    assert_eq!(report.messages[1].text, "done");
    assert!(report.tool_events.is_empty());
    assert!(!directory.path().join("stale.txt").exists());
}
