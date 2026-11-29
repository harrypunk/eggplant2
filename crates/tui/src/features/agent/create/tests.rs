use super::*;
use crate::{data_object::Model, manager::effect::Effect};
use eggplant_agent::{ToolCall, ToolResultStatus};
use eggplant_agent_editor::ToolContext;

fn call(path: &str, content: &str) -> ToolCall {
    ToolCall {
        id: "create-1".to_string(),
        name: "create".to_string(),
        arguments: serde_json::json!({"path": path, "content": content}).to_string(),
    }
}

fn context(directory: &tempfile::TempDir) -> ToolContext {
    ToolContext {
        root: directory.path().to_path_buf(),
        buffers: Vec::new(),
    }
}

#[tokio::test]
async fn creates_buffer_and_persists_new_file_through_normal_save() {
    let directory = tempfile::tempdir().unwrap();
    let call = call("nested/numbers.py", "print('numbers')\n");
    let tool = FileCreation::new();
    let prepared = tool.prepare(&call, &context(&directory)).unwrap();
    assert!(!directory.path().join("nested/numbers.py").exists());
    let PreparedTool::MainThread(operation) = prepared else {
        panic!("expected main-thread creation");
    };
    let mut model = Model::default();

    let outcome = operation.execute(&mut model);
    let buffer_id = editor::BufferId::from_raw(outcome.change.unwrap().buffer_id.as_raw());
    assert_eq!(outcome.result.status, ToolResultStatus::Success);
    assert_eq!(
        model.editor.buffer_text_snapshot(buffer_id).unwrap().text,
        "print('numbers')\n"
    );
    let effect = crate::buffer::save_if_dirty(&mut model, buffer_id).unwrap();
    let Effect::Save(request) = effect else {
        panic!("expected save effect");
    };
    let completion = request.perform().await;
    model.editor.complete_save(completion).unwrap();

    assert_eq!(
        std::fs::read_to_string(directory.path().join("nested/numbers.py")).unwrap(),
        "print('numbers')\n"
    );
}

#[test]
fn execution_rejects_a_file_created_after_preparation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    let call = call("main.rs", "replacement");
    let tool = FileCreation::new();
    let prepared = tool.prepare(&call, &context(&directory)).unwrap();
    std::fs::write(&path, "original").unwrap();
    let PreparedTool::MainThread(operation) = prepared else {
        panic!("expected main-thread creation");
    };
    let mut model = Model::default();

    let outcome = operation.execute(&mut model);

    assert_eq!(outcome.result.status, ToolResultStatus::Error);
    assert!(outcome.change.is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
}

#[test]
fn preparation_creates_no_file() {
    let directory = tempfile::tempdir().unwrap();
    let tool = FileCreation::new();
    tool.prepare(
        &call("numbers.py", "print('numbers')"),
        &context(&directory),
    )
    .unwrap();

    assert!(!directory.path().join("numbers.py").exists());
}
