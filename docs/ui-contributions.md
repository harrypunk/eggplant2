# UI contribution model

The shell page owns layout and composition:

- Explorer/editor/tools rectangles and visibility.
- Popup placement and clamping.
- Modal/input precedence and the context stack, with `ModalController` enforcing one owning modal context across picker/search/jump/merge workflows.
- Focus relationships and terminal cursor suppression.
- Status area and shared theme propagation.
- Top-right transient notifications, rendered above every page without focus, cursor, or modal ownership.

Features own concrete components and receive resolved props. They register contributions only in explicit slots:

```text
PanelSlot.Explorer / PanelSlot.Tools
OverlaySlot.Modal
EditorDecorationPhase.BeforeSelection / AfterSelection
StatusSlot.Message
```

For example, `HistoryListProps` supplies only history state, selection, expanded commit identity, file details, and theme. `CommitDetailProps` similarly supplies detail state, file selection/expansion, diff state, and theme. `ChangeSectionProps` provides changes, selection, expanded diff identity, workspace root, and theme for staged and unstaged sections. Route pages assemble those props from `Model`; the components and their tests operate without application state. `CommitHeaderProps` likewise isolates staged-summary formatting to changes, workspace root, notice, and theme. The page-local `MergePopup` component separates its named query/targets/status layout from pure target-line and status formatting helpers.

Agent presentation follows the same boundary. `features/agent/ui.rs` is only a registration and props adapter; `component/agent/` contains pure dialog, panel, transcript, completion-menu, and help views. Both surfaces consume the provider-neutral `agent_timeline` and share one transcript renderer for user content, thinking, answers, adjacent tools, compaction information, and errors. Assistant Markdown is isolated behind `component/markdown::PreparedMarkdown`; the transcript composes those prepared blocks with plain user/tool rows without changing session text. Their props expose only session, prompt, typed completion candidates, surface-specific navigation state, input mode, focus, storage warning, and theme inputs as needed. Panel layout, chrome, transcript, prompt, and cursor rendering are separate functions, and component tests construct props directly rather than building a global `Model`.

The shell resolves overlay ordering by semantic priority, not accidental registration order. Editor decorations are non-modal and do not suppress the cursor or wrapping. Their render functions receive resolved visual rows, cursor, snapshot, and theme rather than `Model`; duplicate decoration IDs are registration errors. Feature components never query terminal size, perform filesystem work, or install global key handlers.

## Rendering and cursor policy

Rendering reads state and never performs updates or repository/filesystem work. The page computes all contribution rectangles, renders hints before modals, and suppresses the editor cursor whenever an overlay is present. The topmost overlay may publish its own cursor through `with_cursor`; the file picker uses this with the shared Unicode-aware `TextInput` component.

Ratatui `Widget` lifetimes and object safety should not drive a premature trait-object framework. Start with concrete components and small render-contribution adapters, and erase types only where the page boundary demonstrably requires it.

## Registration tests

- Duplicate panel/status slots and overlay IDs fail during registration.
- Modal precedence, cursor hiding, layout clamping, and registration ordering are tested at the shell boundary.
- A test-only feature must prove popup rendering and visibility cleanup through composition-root registration alone, without runtime changes.
