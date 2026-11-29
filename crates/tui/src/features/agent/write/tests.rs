use editor::BufferId;
use eggplant_agent::{ToolCall, ToolResultStatus};
use eggplant_agent_editor::{AgentBufferId, FullFileWrite, ToolContext};

use super::*;
use crate::{
    agent::tools::BufferContext,
    data_object::Model,
    test_utils::{create_buffer, open_file},
};

fn call(buffer_id: BufferId, revision: i32, old_text: &str, new_text: &str) -> ToolCall {
    ToolCall {
        id: "write-1".to_string(),
        name: "edit".to_string(),
        arguments: serde_json::json!({
            "buffer_id": buffer_id.as_raw(),
            "path": "main.rs",
            "expected_revision": revision,
            "old_text": old_text,
            "new_text": new_text,
        })
        .to_string(),
    }
}

fn context(directory: &tempfile::TempDir, buffer: BufferContext) -> ToolContext {
    ToolContext {
        root: directory.path().to_path_buf(),
        buffers: vec![buffer],
    }
}

#[test]
fn preparation_is_immutable_and_requires_a_unique_match() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "before").unwrap();
    let mut model = Model::default();
    let buffer_id = create_buffer(&mut model, "before");
    let buffer = BufferContext {
        buffer_id: AgentBufferId::from_raw(buffer_id.as_raw()),
        path,
        revision: 2,
        text: "before".to_string(),
    };
    let tool = ExactReplacement::new();
    let prepared = tool
        .prepare(
            &call(buffer_id, 2, "before", "after"),
            &context(&directory, buffer.clone()),
        )
        .unwrap();
    assert!(matches!(prepared, PreparedTool::MainThread(_)));
    assert_eq!(
        std::fs::read_to_string(directory.path().join("main.rs")).unwrap(),
        "before"
    );

    assert!(
        tool.prepare(
            &call(buffer_id, 2, "", "after"),
            &context(&directory, buffer.clone()),
        )
        .is_err()
    );

    let mut duplicate = buffer;
    duplicate.text = "before before".to_string();
    assert!(
        tool.prepare(
            &call(buffer_id, 2, "before", "after"),
            &context(&directory, duplicate),
        )
        .is_err()
    );
}

#[test]
fn closed_files_use_path_targets_without_buffer_metadata() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.rs"), "before").unwrap();
    let call = ToolCall {
        id: "write-closed".to_string(),
        name: "edit".to_string(),
        arguments: serde_json::json!({
            "path": "main.rs",
            "old_text": "before",
            "new_text": "after",
        })
        .to_string(),
    };
    let tool = ExactReplacement::new();

    let prepared = tool
        .prepare(
            &call,
            &ToolContext {
                root: directory.path().to_path_buf(),
                buffers: Vec::new(),
            },
        )
        .unwrap();

    assert!(matches!(prepared, PreparedTool::MainThread(_)));
    assert_eq!(
        std::fs::read_to_string(directory.path().join("main.rs")).unwrap(),
        "before"
    );
}

#[test]
fn path_target_prefers_unsaved_open_buffer_text_over_disk() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "before").unwrap();
    let mut model = crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
    let buffer = open_file(&mut model, &path);
    model.editor.enter_insert_mode();
    model
        .editor
        .active_editor()
        .unwrap()
        .insert_text("user ")
        .unwrap();
    model.editor.enter_normal_mode();
    let call = ToolCall {
        id: "write-open-path".to_string(),
        name: "edit".to_string(),
        arguments: serde_json::json!({
            "path": "main.rs",
            "old_text": "user before",
            "new_text": "user after",
        })
        .to_string(),
    };
    let context = crate::agent::context::tool_context(&model).unwrap();
    let prepared = ExactReplacement::new().prepare(&call, &context).unwrap();
    let PreparedTool::MainThread(operation) = prepared else {
        panic!("expected main-thread write");
    };

    let outcome = operation.execute(&mut model);

    assert_eq!(outcome.result.status, ToolResultStatus::Success);
    assert_eq!(
        model.editor.buffer_text_snapshot(buffer).unwrap().text,
        "user after"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "before");
}

#[test]
fn full_file_write_delegates_to_the_revision_checked_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "invalid old content").unwrap();
    let mut model = crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
    let buffer = open_file(&mut model, &path);
    let revision = model.editor.buffer_version(buffer).unwrap();
    let context = crate::agent::context::tool_context(&model).unwrap();
    let call = ToolCall {
        id: "write-full".to_string(),
        name: "write".to_string(),
        arguments: serde_json::json!({
            "buffer_id": buffer.as_raw(),
            "path": "main.rs",
            "expected_revision": revision,
            "content": "fn main() {}\n",
        })
        .to_string(),
    };
    let prepared = FullFileWrite::new().prepare(&call, &context).unwrap();
    let PreparedTool::MainThread(operation) = prepared else {
        panic!("expected main-thread write");
    };

    let outcome = operation.execute(&mut model);

    assert_eq!(outcome.result.status, ToolResultStatus::Success);
    assert_eq!(
        model.editor.buffer_text_snapshot(buffer).unwrap().text,
        "fn main() {}\n"
    );
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "invalid old content"
    );
}

#[test]
fn empty_open_file_is_initialized_in_place() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "").unwrap();
    let mut model = crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
    let buffer = open_file(&mut model, &path);
    let revision = model.editor.buffer_version(buffer).unwrap();
    let context = crate::agent::context::tool_context(&model).unwrap();
    let prepared = ExactReplacement::new()
        .prepare(&call(buffer, revision, "", "fn main() {}\n"), &context)
        .unwrap();
    let PreparedTool::MainThread(operation) = prepared else {
        panic!("expected main-thread write");
    };

    let outcome = operation.execute(&mut model);

    assert_eq!(outcome.result.status, ToolResultStatus::Success);
    assert_eq!(outcome.change.unwrap().path, path);
    assert_eq!(
        model.editor.buffer_text_snapshot(buffer).unwrap().text,
        "fn main() {}\n"
    );
    assert_eq!(model.editor.file_buffer_ids().len(), 1);
}

#[test]
fn partial_buffer_metadata_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.rs"), "before").unwrap();
    let call = ToolCall {
        id: "write-partial".to_string(),
        name: "edit".to_string(),
        arguments: serde_json::json!({
            "buffer_id": 1,
            "path": "main.rs",
            "old_text": "before",
            "new_text": "after",
        })
        .to_string(),
    };

    assert!(
        ExactReplacement::new()
            .prepare(
                &call,
                &ToolContext {
                    root: directory.path().to_path_buf(),
                    buffers: Vec::new(),
                }
            )
            .is_err()
    );
}
