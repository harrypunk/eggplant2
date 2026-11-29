# Eggplant Editor

Eggplant is a small **AI-first, keyboard-driven terminal editor** written in Rust. It aims to make exploration, editing, and future AI-assisted workflows use the same safe application commands and effects rather than separate, tightly coupled integrations.

The current application is intentionally lightweight: it is not a full IDE, a Vim/Helix clone, or a plugin platform.

## What it provides

- A Linux terminal UI built with Ratatui.
- File exploration and multiple UTF-8 text buffers.
- A small Vim-inspired Normal/Insert/Visual editing model with exactly one cursor/selection.
- Automatic persistence after edits and before close/quit, with revision and external-change protection.
- Fuzzy file opening, current/project search, and built-in themes.
- A separate **VCS addon** for branch display, switching/creation, changed files, staging, commits, and inline diffs.
- Narrow boundaries for AI commands instead of direct widget or Helix access.

The **inline AI agent supports fake and OpenAI-compatible providers**, editable `path:line` prompts, shared popup/panel conversations, ordered streaming/interrupt behavior, environment-based credentials, bounded automatic `read`/`grep` tools, approval-free revision-safe exact-text writes and no-overwrite new-file creation, multi-turn provider history, threshold/manual context compaction, and durable finalized-session storage. Startup restores the latest workspace session, `/sessions` switches between saved conversations, `/restore <session-id>` explicitly restores any stored session, and `/new` starts a clean session. SeaORM SQLite is the default local store at `~/.eggplant/ai/data.sqlite`; cloud backends are not bundled.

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
- [Milestone history](docs/milestone-history.md) — implemented architecture and editing slices.
- [Command and effect routing](docs/command-effects.md) — semantic commands and worker completion boundaries.
- [Transient notifications](docs/notifications.md) — source-independent one-shot feedback and expiry composition.
- [UI contributions](docs/ui-contributions.md) — panels, overlays, status slots, and cursor policy.
- [Smoke test](docs/smoke-test.md) — automated and real-terminal validation procedures.
- [Roadmap](PLAN.md) — current state and upcoming reviewable slices.

## Development

```sh
cargo fmt --all
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Feature-specific documentation lives beside the architecture guides rather than in this introduction.
