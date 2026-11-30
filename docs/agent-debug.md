# Headless Agent debugging

Use the headless harness when an Agent/provider/tool interaction fails and terminal rendering is not the thing being investigated. It runs the production `AgentRun`, tool registry, main-thread `ToolExecutor`, editor host, revision checks, and ordinary editor saves without starting the TUI, tmux, provider-login UI, or SQLite session storage.

There are two entry points:

- `agent-debug`: a minimal executable for one real-provider scenario.
- `AgentScenario`: the Rust API used by the executable and by scripted tests with fake providers.

> **Warning:** these are real Agent runs. Unless you inject a fake provider, the selected model can create or modify files. Use a disposable workspace, not your source checkout.

## Quick start

Create the workspace first; `AgentScenario::new` canonicalizes an existing directory and does not create it for you.

```bash
mkdir -p /tmp/eggplant-agent-debug

EGGPLANT_AGENT_API_KEY='<api-key>' \
EGGPLANT_AGENT_BASE_URL='https://api.openai.com/v1' \
EGGPLANT_AGENT_MODEL='gpt-4o-mini' \
cargo run -p eggplant --bin agent-debug -- \
  /tmp/eggplant-agent-debug \
  'Create notes.txt containing hello, then read it back'
```

Run the command from the Eggplant repository root. Quote the prompt even though the executable joins multiple arguments with spaces.

For another OpenAI-compatible provider, change the base URL, model, and key. No provider credential is read from the interactive TUI's login store.

### Environment

| Variable | Required | Default |
| --- | --- | --- |
| `EGGPLANT_AGENT_API_KEY` | Yes | None |
| `EGGPLANT_AGENT_BASE_URL` | No | `https://api.openai.com/v1` |
| `EGGPLANT_AGENT_MODEL` | No | `gpt-4o-mini` |

The executable does not print the API key. Avoid putting a real key in source, shell history, prompts, or committed scripts.

## Read the result

A successful mutation scenario prints output similar to:

```text
Run: Complete
Events: 14 · tools: 2 · changes: 1
Tool create: success
Tool read: success
Changed /tmp/eggplant-agent-debug/notes.txt · revision 1
Assistant:
Created notes.txt and confirmed its contents.
```

Event counts, revisions, tool counts, and answer text depend on the scenario and provider. The assistant excerpt is bounded to 4,096 characters; scenario diagnostics are also bounded.

The executable is deliberately a **tool-use smoke test**, not a general question-answering CLI. It exits nonzero when:

- the run does not complete;
- the provider invokes no tools;
- any tool does not succeed;
- the editor reports a warning, including a failed save.

Therefore, a prompt such as `Explain Rust ownership` may produce a valid answer and still exit nonzero because no tool was needed. For the executable, ask for a small concrete read/create/edit task. For pure conversational experiments, embed `AgentScenario` and inspect `ScenarioReport` directly.

## Debug a failure systematically

1. Use a new empty directory and the smallest prompt that reproduces the problem.
2. Check `Run`, each `Tool ...: status`, `Changed ...`, and `Warning` lines before interpreting the assistant's claim.
3. Reduce consecutive edits to one edit, then add rounds back to find the failing handoff.
4. If the model calls the wrong tool or arguments, use a scripted provider to reproduce the exact stream deterministically.
5. Keep the terminal out of the loop. Only after the headless behavior is correct should you investigate dialog/panel presentation or key routing.

The harness is not a second Agent implementation. It also is not the complete interactive application: session pickers, durable transcript restoration, provider-login workflows, and TUI compaction scheduling are outside this one-run harness.

## Embed `AgentScenario`

The following matches the composition used by `agent-debug`. A new binary in `crates/eggplant` can use that package's existing dependencies; other workspace consumers need the `eggplant-agent-editor`, `eggplant-agent-openai`, `tokio`, and `color-eyre` dependencies.

```rust
use std::{path::PathBuf, sync::Arc};

use color_eyre::eyre::{Result, eyre};
use eggplant_agent_editor::{AgentScenario, ToolRegistry};
use eggplant_agent_openai::{OpenAiConfig, OpenAiProvider};

#[tokio::main]
async fn main() -> Result<()> {
    let workspace = PathBuf::from("/tmp/eggplant-agent-debug");
    let key = std::env::var("EGGPLANT_AGENT_API_KEY")?;
    let config = OpenAiConfig {
        model: Some("gpt-4o-mini".to_string()),
        tools: ToolRegistry::standard().descriptors(),
        ..OpenAiConfig::default()
    }
    .with_api_key(key);
    let provider = OpenAiProvider::new(config)
        .map_err(|error| eyre!(error.into_message()))?;

    let scenario = AgentScenario::new(workspace).map_err(|error| eyre!(error))?;
    let report = scenario
        .run(
            "Create notes.txt containing hello, then read it back",
            Arc::new(provider),
        )
        .await
        .map_err(|error| eyre!(error))?;

    println!("status: {:?}", report.run.map(|run| run.status));
    println!("events: {}", report.events.len());
    println!("tools: {}", report.tool_events.len());
    println!("changes: {}", report.changes.len());
    println!("warnings: {:?}", report.warnings);
    Ok(())
}
```

`run` consumes the scenario and returns one owned `ScenarioReport`. Its fields expose:

- the final `AgentRun` status;
- raw display messages and ordered tool events;
- bounded provider/runtime events for diagnosing retries and continuations;
- editor changes and revisions;
- save or host warnings.

### Cancellation

Obtain the token before `run` consumes the scenario:

```rust
let scenario = AgentScenario::new(workspace)?;
let cancellation = scenario.cancellation_token();
// Clone/move this token into the task or test that decides to cancel.
let report = scenario.run(prompt, provider).await?;
```

Calling `cancellation.cancel()` stops provider/retry progress and prevents later tool handoffs from mutating files. Cancelling before `run` prevents provider contact entirely.

### Retry policy

The executable installs the application's structured retry executor. A bare `AgentScenario` starts with retries disabled, which is convenient for deterministic tests. Use `set_retry_executor` when retry behavior itself is under investigation.

## Deterministic tests without network or credentials

Inject an `AgentProvider` fake instead of constructing `OpenAiProvider`. `ScenarioScript` exposes the same ordered provider rounds used by the repository tests:

```rust
use std::sync::Arc;
use eggplant_agent::{RunStatus, ToolCall};
use eggplant_agent_editor::{AgentScenario, ScenarioRound, ScenarioScript, ToolRegistry};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
# let workspace = std::path::PathBuf::from("/tmp/eggplant-agent-debug");
let mut scenario = AgentScenario::new(workspace)?;
scenario.set_tool_registry(Arc::new(ToolRegistry::standard())); // Optional; standard is the default.
let report = scenario
    .run(
        "inspect dependency configuration",
        ScenarioScript::new(vec![
            ScenarioRound::tool_call(ToolCall {
                id: "grep-1".to_string(),
                name: "grep".to_string(),
                arguments: serde_json::json!({
                    "query": "partialPrefetching",
                    "path": "node_modules/next",
                    "glob": "**/*.md"
                })
                .to_string(),
            }),
            ScenarioRound::answer("found dependency guidance"),
        ])
        .provider(),
    )
    .await?;
assert_eq!(report.run.unwrap().status, RunStatus::Complete);
# Ok(()) }
```

`ScenarioRound::events` supports arbitrary ordered deltas, and `ScenarioRound::failure` injects provider failures for retry tests. The script owns no network credentials. The workspace is an ordinary temporary directory, so JavaScript, Python, Rust, or monorepo dependency layouts can be reproduced without installing packages.

Grep scenarios can cover three explicit scopes: workspace-default ignores, an explicit ignored file/directory path, and `include_ignored`. Use `glob` to narrow large dependency searches; `.git` internals remain excluded and scan limits are reported as truncation.

Command-verification scenarios use the same script API with `name: "bash"`. `LocalCommandExecutor` runs `/bin/sh -lc` in the scenario workspace with a 30-second default timeout, secret-safe environment, and 50 KiB combined-output cap. Nonzero output is retained, and cancellation/timeout kills the process group. Mock package scripts can therefore be tested without installing Bun, Node, Python, or another runtime.

The existing scenarios show complete examples of streamed text, tool calls, failures, cancellation, and consecutive edits:

- [Basic scenario construction and real workspace creation](../crates/agent-editor/src/scenario/tests.rs)
- [Failure, retry, cancellation, consecutive mutation, and safe-edit coverage](../crates/agent-editor/src/scenario/tests/coverage.rs)
- [Executable composition](../crates/eggplant/src/bin/agent-debug.rs)

These tests use temporary directories and require no API key, network, tmux session, or database inspection.
