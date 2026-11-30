use super::*;
use crate::{AgentBufferId, BufferContext};
use eggplant_agent::ToolResultStatus;

fn write_fixture(root: &std::path::Path) {
    std::fs::write(root.join("next.config.ts"), "partialPrefetching: true").unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::create_dir_all(root.join("node_modules/next/dist/docs")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/next/dist/server")).unwrap();
    std::fs::write(
        root.join("node_modules/next/dist/docs/prefetch.md"),
        "Set partialPrefetching explicitly to avoid a warning",
    )
    .unwrap();
    std::fs::write(
        root.join("node_modules/next/dist/server/config-shared.d.ts"),
        "partialPrefetching?: boolean;",
    )
    .unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "secret-config-value").unwrap();
}

fn grep(root: PathBuf, arguments: serde_json::Value) -> ToolResult {
    let call = ToolCall {
        id: "grep-1".to_string(),
        name: "grep".to_string(),
        arguments: arguments.to_string(),
    };
    GrepTool::new().execute(
        &call,
        &ToolContext {
            root,
            buffers: Vec::new(),
        },
    )
}

#[test]
fn dependency_directory_search_finds_ignored_guidance() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let default = grep(
        directory.path().to_path_buf(),
        serde_json::json!({"query":"partialPrefetching"}),
    );
    assert!(default.content.contains("ignored paths excluded"));

    let scoped = grep(
        directory.path().to_path_buf(),
        serde_json::json!({"query":"partialPrefetching", "path":"node_modules/next"}),
    );
    assert_eq!(scoped.status, ToolResultStatus::Success);
    assert!(scoped.content.contains("prefetch.md"));
    assert!(scoped.content.contains("Set partialPrefetching explicitly"));

    let included = grep(
        directory.path().to_path_buf(),
        serde_json::json!({"query":"partialPrefetching", "include_ignored":true}),
    );
    assert!(included.content.contains("prefetch.md"));
}

#[test]
fn glob_narrows_explicit_dependency_searches() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let result = grep(
        directory.path().to_path_buf(),
        serde_json::json!({
            "query":"partialPrefetching",
            "path":"node_modules/next",
            "glob":"**/*.md"
        }),
    );

    assert!(result.content.contains("prefetch.md"));
    assert!(!result.content.contains("config-shared.d.ts"));
}

#[test]
fn include_ignored_never_searches_git_internals() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let result = grep(
        directory.path().to_path_buf(),
        serde_json::json!({"query":"secret-config-value", "include_ignored":true}),
    );

    assert_eq!(result.content, "No matches");
}

#[test]
fn explicit_scopes_cover_python_rust_and_monorepo_dependencies() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join(".gitignore"),
        ".venv/
target/
frontend/node_modules/
backend/.venv/
",
    )
    .unwrap();
    for (relative, content) in [
        (
            ".venv/lib/python3.12/site-packages/decimal_demo.py",
            "Decimal supports fixed-point arithmetic",
        ),
        (
            "target/doc/decimal_demo/index.html",
            "Decimal supports fixed-point arithmetic",
        ),
        (
            "frontend/node_modules/ui/index.ts",
            "Decimal supports fixed-point arithmetic",
        ),
        (
            "backend/.venv/lib/python3.12/site-packages/api_demo.py",
            "Decimal supports fixed-point arithmetic",
        ),
    ] {
        let path = directory.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    for path in [
        ".venv/lib/python3.12/site-packages",
        "target/doc",
        "frontend/node_modules/ui",
        "backend/.venv/lib/python3.12/site-packages",
    ] {
        let result = grep(
            directory.path().to_path_buf(),
            serde_json::json!({"query":"fixed-point", "path":path}),
        );
        assert_eq!(result.status, ToolResultStatus::Success, "scope: {path}");
        assert!(result.content.contains("Decimal supports"), "scope: {path}");
    }
}

#[test]
fn explicit_file_reads_current_open_buffer_text() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("main.ts");
    std::fs::write(&path, "old").unwrap();
    let call = ToolCall {
        id: "grep-1".to_string(),
        name: "grep".to_string(),
        arguments: serde_json::json!({"query":"fresh", "path":"main.ts"}).to_string(),
    };
    let context = ToolContext {
        root: directory.path().to_path_buf(),
        buffers: vec![BufferContext {
            buffer_id: AgentBufferId::from_raw(1),
            path,
            revision: 1,
            text: "fresh".to_string(),
        }],
    };

    let result = GrepTool::new().execute(&call, &context);

    assert_eq!(result.status, ToolResultStatus::Success);
    assert!(result.content.contains("main.ts:1:fresh"));
}
