use std::path::PathBuf;

use editor::BufferId;
use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult, ToolResultStatus};
use serde::Deserialize;

use super::{
    host::{AgentHost, WorkspaceTextReplacement},
    registry::{AgentTool, MainThreadTool, PreparedTool, ToolOutcome},
    tools::{self, ToolContext},
};

#[derive(Debug)]
pub struct ExactReplacement {
    descriptor: ToolDescriptor,
}

impl ExactReplacement {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "write",
                "Apply one exact-text replacement to a workspace text file. Read it first. If read returns buffer metadata, supply both buffer_id and expected_revision; for a closed file, omit both. This must be the only tool call in its round.",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "buffer_id": {"type": "integer", "minimum": 1},
                        "path": {"type": "string", "description": "Workspace-relative file path"},
                        "expected_revision": {"type": "integer"},
                        "old_text": {"type": "string", "minLength": 1},
                        "new_text": {"type": "string"}
                    },
                    "required": ["path", "old_text", "new_text"]
                }),
            )
            .exclusive(),
        }
    }

    fn validated_target(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        arguments: &WriteArguments,
    ) -> Result<(PathBuf, WriteTarget), ToolResult> {
        Self::validate_replacement(call, arguments)?;
        let target = arguments.target(call)?;
        let path = tools::resolve(&context.root, &arguments.path)
            .map_err(|message| tools::error(call, message))?;
        let buffer = context.buffers.iter().find(|buffer| buffer.path == path);
        if let WriteTarget::OpenBuffer {
            buffer_id,
            expected_revision,
        } = target
        {
            buffer
                .filter(|buffer| {
                    buffer.snapshot.buffer_id == buffer_id
                        && buffer.snapshot.revision == expected_revision
                })
                .ok_or_else(|| {
                    tools::error(
                        call,
                        "write buffer ID, path, and revision must match the captured open buffer"
                            .to_string(),
                    )
                })?;
        }
        let source = context
            .source_text(&path)
            .map_err(|message| tools::error(call, message))?;
        Self::unique_match(source.text(), &arguments.old_text)
            .then_some(())
            .ok_or_else(|| {
                tools::error(
                    call,
                    "write requires exactly one old-text match in the current file".to_string(),
                )
            })?;
        Ok((path, target))
    }

    fn validate_replacement(call: &ToolCall, arguments: &WriteArguments) -> Result<(), ToolResult> {
        (!arguments.old_text.is_empty() && arguments.old_text != arguments.new_text)
            .then_some(())
            .ok_or_else(|| {
                tools::error(
                    call,
                    "write old_text must be non-empty and differ from new_text".to_string(),
                )
            })
    }

    fn unique_match(text: &str, old_text: &str) -> bool {
        text.match_indices(old_text).take(2).count() == 1
    }
}

impl AgentTool for ExactReplacement {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn prepare(&self, call: &ToolCall, context: &ToolContext) -> Result<PreparedTool, ToolResult> {
        let arguments: WriteArguments = tools::parse_arguments(call, "write")?;
        let (path, target) = self.validated_target(call, context, &arguments)?;
        let relative = tools::display_path(&context.root, &path);
        Ok(PreparedTool::MainThread(Box::new(
            PreparedExactReplacement {
                call: call.clone(),
                target,
                path,
                relative,
                old_text: arguments.old_text,
                new_text: arguments.new_text,
            },
        )))
    }
}

#[derive(Debug, Clone, Copy)]
enum WriteTarget {
    OpenBuffer {
        buffer_id: BufferId,
        expected_revision: i32,
    },
    WorkspaceFile,
}

#[derive(Debug)]
struct PreparedExactReplacement {
    call: ToolCall,
    target: WriteTarget,
    path: PathBuf,
    relative: String,
    old_text: String,
    new_text: String,
}

impl PreparedExactReplacement {
    fn execute_result(self, host: &mut dyn AgentHost) -> Result<ToolOutcome, ToolResult> {
        let change = match self.target {
            WriteTarget::OpenBuffer {
                buffer_id,
                expected_revision,
            } => host.replace_exact_text(editor::ExactTextReplacement {
                buffer_id,
                path: &self.path,
                expected_revision,
                old_text: &self.old_text,
                new_text: &self.new_text,
            }),
            WriteTarget::WorkspaceFile => {
                host.replace_workspace_text(WorkspaceTextReplacement::new(
                    self.path.clone(),
                    self.old_text.clone(),
                    self.new_text.clone(),
                ))
            }
        }
        .map_err(|error| tools::error(&self.call, error.to_string()))?;
        let result = ToolResult {
            call_id: self.call.id,
            status: ToolResultStatus::Success,
            content: format!(
                "Applied exact replacement to {}; revision is now {}. Automatic save and language synchronization are handled separately; the file is not claimed to be saved.",
                self.relative, change.revision
            )
            .chars()
            .take(512)
            .collect(),
            truncated: false,
        };
        Ok(ToolOutcome::edited(result, change))
    }
}

impl MainThreadTool for PreparedExactReplacement {
    fn execute(self: Box<Self>, host: &mut dyn AgentHost) -> ToolOutcome {
        self.execute_result(host)
            .unwrap_or_else(ToolOutcome::immediate)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteArguments {
    buffer_id: Option<u64>,
    path: String,
    expected_revision: Option<i32>,
    old_text: String,
    new_text: String,
}

impl WriteArguments {
    fn target(&self, call: &ToolCall) -> Result<WriteTarget, ToolResult> {
        match (self.buffer_id, self.expected_revision) {
            (Some(buffer_id), Some(expected_revision)) => Ok(WriteTarget::OpenBuffer {
                buffer_id: BufferId::from_raw(buffer_id),
                expected_revision,
            }),
            (None, None) => Ok(WriteTarget::WorkspaceFile),
            _ => Err(tools::error(
                call,
                "write buffer_id and expected_revision must be supplied together".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use editor::BufferTextSnapshot;

    use super::*;
    use crate::{
        agent::tools::BufferContext,
        data_object::Model,
        test_utils::{create_buffer, open_file},
    };

    fn call(buffer_id: BufferId, revision: i32, old_text: &str, new_text: &str) -> ToolCall {
        ToolCall {
            id: "write-1".to_string(),
            name: "write".to_string(),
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
            path,
            snapshot: BufferTextSnapshot {
                buffer_id,
                revision: 2,
                text: "before".to_string(),
            },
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

        let mut duplicate = buffer;
        duplicate.snapshot.text = "before before".to_string();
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
            name: "write".to_string(),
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
        let mut model =
            crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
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
            name: "write".to_string(),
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
    fn partial_buffer_metadata_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.rs"), "before").unwrap();
        let call = ToolCall {
            id: "write-partial".to_string(),
            name: "write".to_string(),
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
}
