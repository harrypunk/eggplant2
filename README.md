# Eggplant Editor

Eggplant is an experimental **AI-first, keyboard-driven terminal editor** written in Rust. It explored how exploration, editing, and AI-assisted workflows could share safe application commands and effects rather than separate, tightly coupled integrations.

## Project status: on hold

Active development is currently on hold. The repository remains available as a reference implementation and a record of what was learned, not as a claim of production readiness.

**This is not a failure.** It was a good learning experience. The project proved that safe tool execution, revision-checked editing, durable sessions, context compaction, chronological Agent rendering, and headless debugging can work together. It also showed that feature completeness and a large passing test suite do not necessarily produce a smooth editor or a maintainable system for one person.

The current build and documentation are preserved so others can evaluate the tradeoffs rather than just the milestone checkboxes.

## What it provides

- A Linux terminal UI built with Ratatui.
- File exploration and multiple UTF-8 text buffers.
- A small Vim-inspired Normal/Insert/Visual editing model with exactly one cursor/selection.
- Automatic persistence after edits and before close/quit, with revision and external-change protection.
- Fuzzy file opening, current/project search, and built-in themes.
- A separate **VCS addon** for branch display, switching/creation, changed files, staging, commits, and inline diffs.
- Narrow boundaries for AI commands instead of direct widget or Helix access.

The **inline AI agent supports fake and OpenAI-compatible providers**, editable `path:line` prompts, shared popup/panel conversations, ordered streaming/interrupt behavior, environment-based credentials, bounded automatic `read`/`grep`/`bash` tools, approval-free revision-safe exact-text writes and no-overwrite new-file creation, multi-turn provider history, threshold/manual context compaction, and durable finalized-session storage. Startup restores the latest workspace session, `/sessions` switches between saved conversations, `/restore <session-id>` explicitly restores any stored session, and `/new` starts a clean session. SeaORM SQLite is the default local store at `~/.eggplant/ai/data.sqlite`; cloud backends are not bundled.

## Run

```sh
cargo run -p eggplant -- [FILE_OR_FOLDER]
```

Without a path, Eggplant opens the empty editor. A file opens a buffer; a folder opens a workspace explorer without implicitly opening a document.

The application reads `~/.eggplant/config.toml` when present. See `config.example.toml` for options and `docs/key-input.md` for the complete keyboard reference. Agent storage uses SQLite at `~/.eggplant/ai/data.sqlite`; set `session_db` to override it. MySQL/PostgreSQL drivers are not bundled.

## Architecture

```text
crates/
├── agent-openai/ # OpenAI-compatible provider adapter with SSE decoding
├── agent-storage/ # Provider-neutral session and credential storage ports
├── agent-storage-seaorm/ # SeaORM SQLite adapter and migrations
├── agent/     # Independently publishable, provider-neutral agent session API
├── agent-editor/ # UI-neutral agent/editor orchestration, tools, and session runtime
├── app/       # UI-neutral application capabilities and provider interfaces
├── editor/    # Documents, buffers, editing, viewport, and persistence
├── eggplant/   # Executable startup and concrete provider/storage composition
├── tui/       # Terminal runtime, application state, features, and rendering
└── vcs/       # Optional Git capability with private Helix/Gitoxide types
```

Eggplant uses selected Helix primitives without adopting Helix's terminal application, keymaps, or editor controller. One Elm-style event/update/effect loop owns state transitions, while background work returns completion messages.

Agent tools use provider-neutral IDs, JSON Schema descriptors, and concurrency metadata from `crates/agent`. One application `ToolRegistry` drives both execution and the descriptors injected into OpenAI-compatible providers. Read/grep execute immediately; exact replacement and file creation revalidate on the main thread through the high-level `AgentHost`, then use common explicit-ID auto-save and language-synchronization effects. No approval modal or provider-side hardcoded tool catalog is involved.

The VCS integration is an **addon**, not a requirement of the core editor. Editing and persistence do not depend on Git or on the VCS page.

## Documentation

- [Key input](docs/key-input.md) — complete keybindings, input contexts, and sequence behavior.
- [Editor design](docs/editor-design.md) — core document, buffer, viewport, and persistence invariants.
- [Feature architecture](docs/feature-architecture.md) — extension ownership and dependency rules.
- [AI agent architecture](docs/agent.md) — inline chat, shared session, streaming, and runtime boundaries.
- [Agent tools](docs/agent-tools.md) — bounded read/grep and automatic revision-safe write/create contracts.
- [Agent persistence](docs/agent-persistence.md) — SQLite storage, SeaORM adapter boundary, search, and cloud rollout.
- [Headless Agent debugging](docs/agent-debug.md) — real-provider `agent-debug` usage, output, and the `AgentScenario` API.
- [Language services](docs/lsp.md) — lightweight LSP navigation, diagnostics, and runtime ownership.
- [External language-server configuration](docs/language-configuration.md) — user-configured external tools and provider-neutral interfaces.
- [VCS addon](docs/vcs.md) — optional Git status, staging, and diff workflows.
- [Filesystem](docs/filesystem.md) — opening, previews, background work, and mutation rules.
- [Themes](docs/theme.md) — built-in themes and resolved styles.
- [Theme providers](docs/theme-providers.md) — proposed adapter architecture for external theme formats.
- [Command and effect routing](docs/command-effects.md) — semantic commands and worker completion boundaries.
- [Transient notifications](docs/notifications.md) — source-independent one-shot feedback and expiry composition.
- [UI contributions](docs/ui-contributions.md) — panels, overlays, status slots, and cursor policy.
- [Smoke test](docs/smoke-test.md) — automated and real-terminal validation procedures.
- [Roadmap](PLAN.md) — current state and upcoming reviewable slices.

## Lessons learned

### The codebase outgrew one maintainer

The project started with a small editor boundary, but grew into many crates, provider-neutral records, lifecycle enums, effect adapters, storage ports, and UI projections. Individually, many of those boundaries are reasonable. Together, they became difficult for one developer to understand, track, and sustain. A change in one area could require coordinated changes across the agent session, runtime, tools, persistence, TUI adapter, component props, and tests.

SOLID names and interface segregation did not automatically make the whole system easy to work on. More interfaces also meant more navigation and more state transitions to remember. In hindsight, fewer crates and fewer generalized abstractions would have made the tradeoffs clearer. The architecture should have been judged by how quickly one person could make a correct change, not by the number of contracts or passing tests.

### What to learn from Helix

[Helix](https://helix-editor.com/) shows the value of investing in the editing core before expanding the feature surface. Cursor movement, selection, transactions, viewport calculations, and rendering need to feel correct and immediate every frame. Reusing those proven primitives can avoid both subtle correctness bugs and avoidable adapter work.

Future work should measure frame latency and interaction latency before adding abstractions. Rendering should stay close to document state and avoid unnecessary allocation, reparsing, and full-view work. Interfaces should be introduced only when a concrete consumer needs them, and a small implementation with direct data flow is often easier to optimize than a deeply composed one. A responsive editor is a prerequisite for an AI editor, not a feature to catch up with later.

### Why the Agent did not match Pi

[Pi](https://github.com/earendil-works/pi) integrates its provider loop, tools, session history, and terminal presentation around a coherent interaction model. Eggplant reached many of the same feature names, but not the same level of confidence or usability:

- **Foundational behavior arrived late.** Chronological message/tool ordering, bounded command execution, dependency-aware search, and correct paste handling required substantial late rework. Those should have been proven in one small end-to-end workflow before expanding the architecture.
- **The Agent sometimes worked around missing capabilities.** Before scoped dependency search and bounded shell execution, the model relied on repeated reads and grep calls instead of direct verification. That produced more tool traffic and less useful answers even when the individual tools were correct.
- **The editing experience did not provide a strong enough base.** Cursor and line interaction felt less responsive than mature editors. An Agent UI built on that foundation could not feel as smooth as Pi's more mature interaction model, regardless of how complete the provider contracts looked.
- **The project optimized for milestones rather than sustained use.** Tests demonstrated many invariants, but they did not capture every performance problem, awkward interaction, or integration cost. Daily-use responsiveness and simplicity should have been acceptance criteria from the first vertical slice.

The useful lesson is not to copy more of Pi. It is to prove one responsive workflow—read, reason, edit, verify, render—before generalizing it. Pi's design is most valuable as a guide to coherent behavior, not as a list of features to reproduce.

## Development

The preserved source can still be built and tested:

```sh
cargo fmt --all
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Feature-specific documentation lives beside the architecture guides rather than in this introduction.
