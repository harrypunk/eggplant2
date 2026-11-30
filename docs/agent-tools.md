# Agent tools

Status: bounded `read` and `grep`, revision-safe exact-text `edit` and full-file `write`, no-overwrite `create`, and bounded local `bash` are implemented through provider tool calls. All six execute automatically without built-in approval prompts; broader mutations remain deferred.

The model sees small, stable tools. Eggplant owns validation and execution. Tools reuse existing capabilities where those capabilities already enforce the required invariant, and introduce a narrow adapter where an agent-safe precondition is missing.

## Existing Eggplant reuse map

| Capability | Existing source | Agent decision |
| --- | --- | --- |
| Text acceptance | `editor/src/document.rs` | Reuse `read_text_file` for regular-file/UTF-8/NUL checks, but add workspace authorization, symlink policy, and byte/line limits; it is not a complete agent `read`. |
| Owned snapshots | `editor/src/snapshot.rs`, `features/buffer_grep/work.rs` | Reuse owned `BufferId` + revision + text; `buffer_text_snapshot(id)` covers active and non-active buffers without activation. |
| Workspace traversal/search | `capabilities/search.rs`, `features/project_grep/work.rs`, `capabilities/filesystem.rs` | Reuse smart-case regex, ignore policy, and traversal, extracting a public bounded core where current functions are private. Do not invoke external grep. |
| Editor mutation | `editor/src/session.rs`, `active_editor/editing.rs`, `features/editing/target.rs` | Expose neutral `WorkspaceTextReplacement` with optional `BufferBinding` through `AgentHost`; only the adapter constructs `ExactTextReplacement`. |
| Save/reload | `editor/src/save.rs`, `session.rs`, `shell/buffer.rs`, `features/external_sync.rs` | Let `ToolExecutor` apply common after-edit effects for `EditorChange`; the composition adapter coordinates explicit-ID save/language sync for active and non-active buffers. |
| File creation | `capabilities/filesystem.rs`, `editor/src/session.rs` | Let `FileCreation` prepare a main-thread request and the `AgentHost` composition reuse `CreateTarget`/no-overwrite creation, `DocumentFactory::open`, and `create_file_document`; do not add an agent-specific filesystem writer. |

These are boundaries to reuse, not permission to reach through private feature state or make optional VCS a dependency of the agent.

## Common contract

Every tool invocation has:

- Current session and `RunId`.
- Provider-supplied call ID, preserved in the result.
- Stable `ToolId` and tool-validated arguments described by the descriptor's JSON Schema.
- Workspace root and the editor context captured for this call.
- Cancellation and output limits.

Every result has:

- The same call ID.
- Success, error, or cancellation status for new executions. `ToolResultStatus::Rejected` remains only for historical/storage compatibility; new executions do not use it.
- Bounded text/structured content suitable for the provider.
- A truncation indicator when output was limited.

There is no separate approval payload, pending approval state, or approval-only diff. Tool call IDs are correlation identities, not authorization tokens. A valid ID does not make an unsafe request valid. Persist only bounded tool arguments/results; large artifacts need a separate reference model. See [Agent persistence](agent-persistence.md).

## Unified registry and provider declarations

The independently publishable `eggplant-agent` crate defines provider-neutral `ToolId`, `ToolDescriptor`, and `ToolConcurrency::{Shared, Exclusive}`. Each descriptor contains an ID, description, JSON Schema `parameters` value, and concurrency. Optional prompt summaries/guidelines let the active tool contribute usage policy to the provider-neutral system instructions without hardcoding IDs in an adapter. The schema tells providers what arguments to emit; each Rust tool still parses and validates its own arguments before execution.

The production composition constructs one standard application `ToolRegistry` whose single registration list contains `ReadTool`, `GrepTool`, `ExactReplacement`, `FullFileWrite`, `FileCreation`, and `ShellTool`. Registration rejects duplicate or empty tool IDs and empty descriptions. Typed round validation distinguishes malformed calls from an `Exclusive` tool appearing with any other call. `edit`, `write`, `create`, and `bash` are exclusive; `read` and `grep` are shared. Malformed rounds remain terminal; exclusive batches return corrective results without executing their mutations.

That registry is the only tool dispatch boundary. Neither the application run engine nor the immediate tool implementations select behavior through tool-name `match` arms: `ToolRegistry::prepare` looks up the `ToolId`, invokes its `AgentTool`, and returns an error result for an unknown ID. `ToolRegistry::descriptors` feeds `AgentState::tool_descriptors()` for provider composition, while that same registry prepares every execution, so declaration and behavior cannot silently diverge.

`OpenAiConfig` accepts those descriptors as an injected `Vec<ToolDescriptor>` (or through `with_tools`). Both static provider configuration and `OpenAiFactory` receive the runtime registry's descriptors. OpenAI request rendering emits only the supplied IDs, descriptions, and JSON Schema parameters; it has no hardcoded built-in tool declarations. An empty injected list therefore declares no tools.

### Tool authors versus application integrators

`AgentTool`, `ImmediateTool`, `MainThreadTool`, `ToolContext`, `AgentHost`, and their request/outcome DTOs form the tool-author boundary. Buffer identity, revisions, text, paths, and confirmed changes use agent-owned types such as `AgentBufferId`, `BufferBinding`, and `AgentChange`; they do not expose `editor::BufferId`, `BufferTextSnapshot`, `ExactTextReplacement`, `EditorChange`, or `app::workspace::CreateTarget`. Tools never manage Helix documents, views, history, persistence, provider requests, or terminal state.

`ToolExecutionContext` and `ToolExecutionOutcome` belong to the application-integrator boundary. `execution.rs` converts a confirmed neutral `AgentChange` into the editor's internal change representation, and the TUI adapter owns save/language effects. A future `eggplant-agent-tools` crate can extract the neutral author SPI without changing tool implementations; that crate split waits for a real external consumer.

## Shared validation

Before execution:

1. Resolve the registered `ToolId` and check the tool-specific argument shape against its implementation contract.
2. Resolve the target against the fixed workspace root.
3. Canonicalize existing paths and validate symlink/parent rules.
4. Enforce the fixed workspace scope; current tools provide no per-call/session approval or grant that widens it.
5. Reject unsupported file types, invalid UTF-8 where text is required, and over-limit input.
6. Revalidate the expected buffer/document revision immediately before mutation.

Validation failures return a bounded tool error to the model and concise UI feedback. They must not panic, silently change the target, or retry as a more powerful operation. A provider response stopped for length must not execute its tool calls: parseable-looking arguments may be truncated.

## `read`

Read a bounded range from one text file or one open buffer snapshot.

### Inputs

- Path, or an explicitly supported buffer reference.
- Optional one-based start line and line count.
- Optional byte/character limit governed by the tool, not by the model.

### Behavior

- For an open buffer, use an owned agent-facing `BufferContext` when the request needs current unsaved text.
- For an on-disk file, reuse regular-file/text acceptance and workspace path rules.
- Preserve line numbers in output so the model can reference the source accurately.
- Do not follow a symlink outside the workspace or read arbitrary sensitive files.
- Return a truncation marker and next-range information when useful.

Reads use explicit line ranges over whole-file prompts. Large-file support means bounded access, not loading unlimited content into the prompt.

## `grep`

Search current buffer text or workspace files using Eggplant's existing smart-case/regex and traversal policy.

### Inputs

- Smart-case regular expression.
- Optional workspace-relative file **or directory** path.
- Optional glob for narrowing searched files.
- Optional `include_ignored` for a deliberate broad workspace search.
- Bounded result count and context-line count.

### Behavior

- `app::search` owns neutral queries, scopes, limits, rows, and reports. `SearchCandidates` discovers paths and `SearchTextSource` supplies bounded UTF-8 snapshots; the Agent adapter adds open-buffer snapshots through `ToolContext` without coupling the core to `ToolResult` or `Model`.
- Workspace-default search preserves the human ignore policy. An explicit file/directory path includes ignored files, so `path: node_modules/next` can inspect dependency documentation. `include_ignored` opts into broad ignored-file search; `.git` internals remain excluded in every scope.
- Optional globs narrow large dependency searches. Canonical workspace containment, symlink rejection, regular-file checks, and invalid-UTF-8 rejection remain mandatory.
- Search runs in a blocking effect with request identity; terminal input remains responsive.
- Results contain path, line number, matching text, and bounded context. Deterministic scan-file/total-byte limits join the existing per-file, match, and output caps.
- Empty results distinguish ignored exclusion, skipped files, and truncated scans. File, byte, match, and output truncation are explicit and actionable.

Do not invoke an external `grep`/shell command or create a second regex/ignore implementation. Do not bypass project ignore rules implicitly: broad ignored access requires an explicit path or `include_ignored`.

## `edit` (exact replacement)

The edit tool is narrow: replace exactly one non-overlapping old-text match in an existing workspace text file. Open-buffer reads return `BufferId` and revision metadata, which the model supplies together for strict revision validation. A closed-file read has no buffer metadata, so the model omits both fields and writes by path. Old text must differ from the replacement. An empty `old_text` is valid only when the current target is empty, providing safe in-place initialization without using `create` or choosing another filename; nonempty files still require exactly one nonempty match. Whole-file creation, delete, rename, and arbitrary patch formats are separate tools/slices.

### Inputs

- Workspace-relative path.
- For an open buffer, explicit `BufferId` and expected document revision supplied together.
- For a closed file, no buffer ID or expected revision; current content is validated through the bounded file read.
- Exact old text.
- Replacement text.

### Required sequence

1. `ExactReplacement::prepare` validates the canonical path, exactly one old-text match in the current open-buffer or bounded disk snapshot, and any supplied open-buffer identity/revision without changing the file, then returns `PreparedTool::MainThread`.
2. With the exclusive edit as the only call in its round, the worker emits generic `MainThreadToolRequested` plus an owned provider-neutral `AgentContinuation` and exits without completing the run. It never blocks on a UI channel.
3. On the main update path, `ToolExecutor` uses `ToolExecutionContext` to capture fresh `ToolContext` and re-prepare the call through `ToolRegistry`. This repeats current buffer identity, canonical path, expected revision, and exact-old-text validation rather than executing stale worker preparation.
4. The prepared `MainThreadTool` calls `AgentHost::replace_workspace_text` with an optional neutral buffer/revision binding. The `Model` composition delegates to `EditorSession`; `WorkspaceEditor` prefers an existing in-memory buffer, opens a closed file when necessary, and restores the previously active buffer. Save-in-flight state and revision are checked before one undoable transaction. Inactive edits use detached view state internally.
5. The host returns neutral `AgentChange { buffer_id, path, revision }`. `ToolExecutor` records the result and converts it at the application boundary for the composition adapter's common after-edit effects, coordinating auto-save and language synchronization explicitly by editor `BufferId` rather than relying on active-document behavior.
6. `ToolExecutor` captures fresh context and offers the continuation to the shared post-tool gate, which resumes the provider after any required compaction. Subsequent reads cannot reuse pre-write text. Success means the transaction was accepted, not that persistence succeeded; save failures remain visible and never imply automatic rollback. Handoffs return explicit ignored/completed/failed outcomes: stale or duplicate calls execute nothing, provider/context/continuation failures fail the active run instead of leaving it pending, and a post-edit resume failure still returns the `EditorChange` for normal save coordination.

If the revision or exact text changed, Eggplant returns a conflict error. The model may request a fresh read and try again; it cannot force the edit. A save already in flight for the target is also a retryable conflict, and switching the active buffer alone is not a conflict.

There is no approval step in this sequence: no `y`/`n` handling, mutation-specific `Esc` behavior, pending approval state, approval modal, or approval-only diff. `Ctrl-F7` retains its ordinary active-run cancellation meaning.

### Complete existing-file rewrite

`write` accepts a workspace-relative path, complete replacement `content`, and the same optional buffer/revision binding as `edit`. It is a delegating adapter: `FullFileWrite` reads the current bounded snapshot, constructs a whole-document old/new replacement, and delegates to `ExactReplacement` preparation and the same `AgentHost` execution path. Fresh main-update validation therefore retains path, revision, exact-current-content, save-in-flight, and undo-history checks. The target must already exist; new files use `create`, and targeted changes use `edit`.

### New-file creation

`create` accepts only a workspace-relative path and full text content. `FileCreation::prepare` rejects existing paths and directories, then returns a main-thread operation. It uses the same exclusive-round `MainThreadToolRequested`/`ToolExecutor` flow as exact replacement, including fresh main-update re-preparation to catch a target created after worker validation. The `AgentHost` implementation in `adapter.rs` validates the neutral relative path through `CreateTarget`, then composes `filesystem::create` no-overwrite creation, `DocumentFactory::open` syntax-aware buffer creation, and `EditorSession::create_file_document` full-text initialization. Its neutral `AgentChange` drives the ordinary after-edit auto-save/language-sync pipeline through the executor adapter, so nested paths and first-save persistence need no agent-specific filesystem writer. Existing-file `edit` retains its exact old-text/revision contract, while full-file `write` delegates to that same pipeline.

### What not to do

- Do not invoke Normal/Insert active-buffer key commands as an unattended API.
- Do not write directly with unrestricted `std::fs::write` for an open buffer.
- Do not bypass auto-save, external-modification conflict checks, or dirty-buffer state.
- Do not let one automatic tool execution weaken validation for later calls, other paths, Git operations, or shell commands.
- Do not accept a model-generated `BufferId`/revision as authoritative without matching it to current editor state.

Where existing “write” functionality is filesystem-oriented rather than revision-aware editing, add the narrow editor adapter instead of forcing the agent through an unsafe API.

## `bash` (bounded verification)

`bash` runs one local `/bin/sh -lc` command in the fixed workspace for build/test verification. `CommandRequest`/`CommandResult` and the consumer-sized `CommandExecutor` port keep the tool adapter independent from process management. `LocalCommandExecutor` owns process groups, output readers, environment, timeouts, and cleanup; headless tests can inject small fakes.

- Commands have a 30-second default timeout and a 120-second maximum, no caller-selected working directory, no interactive stdin, and no supported detached/background mode.
- Cancellation and timeout kill the process group and reap output readers. The active run's `CancellationToken` reaches the executor through default-compatible preparation hooks; other tools retain their existing behavior.
- Environment uses a small locale/path/runtime allowlist and never forwards provider credentials or session secrets.
- Combined stdout/stderr is capped at 50 KiB and truncation is explicit. Success, nonzero exit, timeout, cancellation, spawn failure, and I/O failure remain distinct; nonzero output is retained and no mutation is replayed automatically.
- `bash` is exclusive so shell mutations cannot race another tool call in the same round. Use actual build/test evidence instead of claiming success from source inspection alone.

## Automatic execution model

Following Pi core's lack of built-in tool approval prompts, `read`/`grep` and `edit`/`write`/`create`/`bash` execute automatically after validation. Eggplant has no per-call or session approval setting, `y`/`n` approval keys, approval modal, pending approval state, or approval-only diff. Automatic execution does not relax canonical workspace paths, `BufferId`/revision/exact-match checks, no-overwrite creation, exclusive-round rules, fresh main-update validation, save ordering, or cancellation.

Validation and execution failures produce honest error results; cancellation remains explicit. `ToolResultStatus::Rejected` is retained only for historical/storage compatibility; new executions never produce it. Legacy `waiting_for_approval` storage rows restore as cancelled rather than as active continuations.

## Tool execution and agent loop

`AgentTool::prepare` returns `PreparedTool::{Immediate, MainThread}` on success. Read/grep produce immediate bounded results in the worker. Edit/write/create prepare main-thread operations and hand off from captured worker context to the main update path:

```text
model tool request (exclusive call is alone in its round)
  → ToolRegistry validates the round and prepares against captured context
  → MainThreadToolRequested + owned AgentContinuation
  → main-update ToolExecutor through ToolExecutionContext
  → capture fresh context and re-prepare through the same registry
  → MainThreadTool executes through AgentHost, or returns an error
  → record result + common EditorChange after-edit effects
  → explicit-ID save/language sync + fresh context capture
  → tool result enters the post-tool continuation gate
  → resume after any required compaction
```

The main-thread request and continuation are generic tool machinery, not a mutation-specific event or session state. `MainThreadTool` receives only high-level `AgentHost` capabilities; Helix views, documents, history, and construction remain behind the composition adapter. `ToolOutcome` carries a `ToolResult` plus an optional neutral `AgentChange { buffer_id, path, revision }`, allowing `execution.rs` to record execution and apply common after-edit behavior without per-tool arms. The adapter's save and language synchronization are effects: tool success never falsely claims that a save completed.

The agent loop follows Pi's `packages/agent/src/agent-loop.ts`: there is no fixed tool-step or tool-call limit. It continues while new calls arrive and stops on natural completion, error/abort, an explicit end decision, or user cancellation. Output-size, validation, path/revision, exclusive-round, and cancellation policies provide the safety boundaries instead of an arbitrary round cutoff.

## Adding a tool

For a tool that uses existing immediate context or `AgentHost` capabilities, the complete implementation path is:

1. Implement `AgentTool`, including its provider-neutral `ToolDescriptor`, JSON Schema parameters, concurrency, argument validation, and `prepare` behavior. Implement `MainThreadTool` only when the prepared operation needs main-thread host access.
2. Add the implementation once to `ToolRegistry::standard`'s registration list.
3. Add focused tool/registry/execution tests and update the relevant documentation.

No new `AgentEvent` or `RunStatus`, tool-specific UI or storage state, provider-adapter declaration, or name-dispatch arm is required. Existing OpenAI composition automatically declares the new registry descriptor, while existing runtime/execution code automatically prepares and runs it.

If the tool needs a genuinely new host capability, extend `host.rs`'s high-level `AgentHost` and its `Model` implementation in `adapter.rs`; keep Helix/filesystem/document-composition details there. The generic run loop, executor, events, session/run status, UI, storage, and provider adapters remain unchanged. Sessions remain strictly linear, and tool extensibility does not introduce approval or branching workflows.

## Result bounds

Concrete defaults and their boundaries are tested. The contract requires limits for:

- Bytes/characters per read.
- Lines and context per result.
- Grep matches and total output.
- Transcript entries and retained tool detail.
- Cumulative tool output and provider input.

Limits should produce useful truncation metadata. Do not simply cut a UTF-8 string at an arbitrary byte or hide the fact that content was omitted.

### Implemented defaults

| Bound | Current limit |
| --- | --- |
| Tool arguments | 16 KiB per call; unsupported fields are rejected |
| File/snapshot input | 1 MiB per file, read with an extra-byte overflow check |
| `read` range | One-based offset; 1–200 lines per call |
| `grep` results | Smart-case regex compiled once; 50 matching lines and 0–2 context lines |
| Grep traversal | 1,000 candidate files and 8 MiB total scanned text per request; explicit truncation metadata |
| Tool result | 50 KiB per call, with a UTF-8-safe `[truncated]` marker |
| Run tool activity | No fixed round/call count; natural completion or cancellation |
| Cumulative provider tool output | 100 KiB per run; another tool round after exhaustion fails explicitly |
| Retained tool events | 50 entries; results correlate with both call ID and current `RunId` |
| Panel preview | Two lines and 240 characters, plus an explicit truncation indicator |

Workspace grep uses the shared ignore policy and sorted path traversal. It processes one bounded file at a time rather than retaining all workspace text. A provider-round `Complete` event is not emitted to the session until the run has no further tool work; failed or cancelled rounds never execute queued calls.

## Deferred tools

The following require separate review and should not appear as accepted no-ops in the first tool registry:

- Unbounded, interactive, detached, or persistent shell/process execution.
- Delete/rename/copy operations.
- Multi-file patches and automatic LSP workspace edits.
- Git stage/commit/reset/branch/merge operations.
- Network fetch, browser, credential, or secret-reading tools.
- Third-party dynamic tool loading.

Each needs its own path, validation, output, and failure semantics. A general `run_command` tool must not become a shortcut around those contracts.

## Required tests

For each tool, cover:

- Valid input and deterministic bounded output.
- Wrong argument shape, unknown tool, and unsupported file type.
- Workspace escape, absolute path abuse, symlink parent escape, and sensitive-file denial.
- Empty results, Unicode, large files, result caps, and truncation metadata.
- Cancellation and stale run/request completion.
- Duplicate tool registration, invalid/duplicate call IDs, exclusive-round violations, unknown-tool errors, and descriptors matching executions.
- `MainThreadToolRequested` continuation identity and captured-context/fresh-main-update re-preparation mismatches.
- Buffer/path/revision/exact-text conflicts and no-overwrite races.
- Injected OpenAI declarations containing exactly the registry descriptors.
- Save failure and honest user/provider result reporting.
- Preservation of ordinary editing when provider or tool execution fails.

Workspace tests use temporary directories and scripted fake providers; they require no real model, network, credentials, or user home directory.
