use crate::data_object::Model;
use editor::BufferTextSnapshot;
use eggplant_agent::{ToolCall, ToolResult, ToolResultStatus};

use super::*;

fn call(name: &str, arguments: &str) -> ToolCall {
    ToolCall {
        id: "call-1".to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
    }
}

fn context(directory: &tempfile::TempDir) -> ToolContext {
    ToolContext {
        root: directory.path().to_path_buf(),
        buffers: Vec::new(),
    }
}

#[test]
fn read_is_bounded_and_rejects_workspace_escape() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "one\ntwö🙂\nthree\nfour").unwrap();
    let context = context(&directory);
    let result = execute(
        &call("read", r#"{"path":"main.rs","offset":2,"limit":2}"#),
        &context,
    );
    assert_eq!(result.content, "2:twö🙂\n3:three\n\n[truncated]");
    assert!(result.truncated);

    [
        r#"{"path":"/etc/passwd"}"#,
        r#"{"path":"../outside"}"#,
        r#"{"path":"main.rs","offset":0}"#,
        r#"{"path":"main.rs","limit":201}"#,
    ]
    .into_iter()
    .map(|arguments| execute(&call("read", arguments), &context))
    .for_each(|result| assert_eq!(result.status, ToolResultStatus::Error));
}

#[cfg(unix)]
#[test]
fn read_rejects_symlink_escape() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, workspace.path().join("link.txt")).unwrap();

    let result = execute(
        &call("read", r#"{"path":"link.txt"}"#),
        &context(&workspace),
    );
    assert_eq!(result.status, ToolResultStatus::Error);
    assert!(!result.content.contains("secret"));
}

#[test]
fn read_and_grep_can_use_the_current_buffer_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.rs");
    std::fs::write(&path, "hello").unwrap();
    let mut model = Model::default();
    let buffer = crate::test_utils::create_buffer(&mut model, "hello");
    let context = ToolContext {
        root: directory.path().to_path_buf(),
        buffers: vec![BufferContext {
            path,
            snapshot: BufferTextSnapshot {
                buffer_id: buffer,
                revision: 2,
                text: "changed HELLO".to_string(),
            },
        }],
    };
    let result = execute(&call("read", r#"{"path":"main.rs"}"#), &context);
    assert!(result.content.contains("changed HELLO"));
    assert!(
        result
            .content
            .contains(&format!("buffer:{buffer} revision:2"))
    );

    let result = execute(
        &call("grep", r#"{"query":"changed","path":"main.rs"}"#),
        &context,
    );
    assert!(result.content.contains("main.rs:1:changed HELLO"));
}

#[test]
fn grep_is_sorted_smart_case_bounded_and_explicitly_truncated() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("b.txt"), "needle\n").unwrap();
    std::fs::write(directory.path().join("a.txt"), "NEEDLE\n").unwrap();
    let result = execute(&call("grep", r#"{"query":"needle"}"#), &context(&directory));
    assert_eq!(result.status, ToolResultStatus::Success);
    assert!(result.content.starts_with("a.txt:1:NEEDLE\n"));
    assert!(result.content.contains("b.txt:1:needle\n"));

    std::fs::write(directory.path().join("many.txt"), "needle\n".repeat(60)).unwrap();
    let result = execute(
        &call("grep", r#"{"query":"needle","path":"many.txt"}"#),
        &context(&directory),
    );
    assert!(result.truncated);
    assert!(result.content.ends_with("[truncated]"));
    assert_eq!(
        result.content.matches("many.txt:").count(),
        MAX_GREP_MATCHES
    );
}

#[test]
fn invalid_arguments_regexes_and_large_files_are_tool_errors() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("main.rs"), "hello").unwrap();
    let large = directory.path().join("large.txt");
    std::fs::write(&large, vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
    [
        ("read", "not-json"),
        ("read", r#"{"path":"large.txt"}"#),
        ("read", r#"{"path":"main.rs","extra":true}"#),
        ("grep", r#"{"query":"["}"#),
        ("grep", r#"{"query":"x","context":3}"#),
        ("unknown", "{}"),
    ]
    .into_iter()
    .map(|(name, arguments)| execute(&call(name, arguments), &context(&directory)))
    .for_each(|result| assert_eq!(result.status, ToolResultStatus::Error));
}

#[test]
fn cumulative_result_truncation_preserves_utf8() {
    let result = ToolResult {
        call_id: "call-1".to_string(),
        status: ToolResultStatus::Success,
        content: "é🙂".repeat(100),
        truncated: false,
    };
    let result = bound_result(result, 31);
    assert!(result.content.len() <= 31);
    assert!(result.content.is_char_boundary(result.content.len()));
    assert!(result.content.ends_with("[truncated]"));
    assert!(result.truncated);
}
