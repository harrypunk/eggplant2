# Feature authoring checklist

Use this guide when adding an internal Eggplant feature through the M6 contribution contracts. It describes the current APIs; it is not an external-plugin ABI.

## Current module layout

- `features/`: user-facing workflows, their state, input/commands, effects, UI, and tests.
- `capabilities/`: shared document opening, filesystem traversal, file watching, search, and register/clipboard services.
- `shell/`: buffer switching, command menu, focus, and lifecycle coordination.
- `component/`, `manager/`, and `page/`: reusable rendering, input/effect registries, and shell layout.
- Root `lib.rs` re-exports module groups so existing `crate::feature_name` paths remain stable.

A feature should live under `features/` and depend on narrow capabilities, not add domain logic to `shell/` or shared components. Put genuinely reusable services under `capabilities/` only when they have a real consumer.

## 1. Start with the feature boundary

Before writing code, identify:

- Feature-owned state and invariants.
- Semantic commands and stable string IDs.
- Whether updates are pure or require effects.
- Whether the feature contributes a panel, overlay, or status item.
- Which existing capabilities it needs, such as document opening or dirty-save handling.
- Tests that prove behavior and registration conflicts.

Keep feature state, messages, update logic, effects, components, and tests together when practical. Do not add new arms to `MessageManager` or the runtime effect executor as a first step.

## 2. Add explicit typed state

Add a feature state type and compose it in `Model`. Static internal features should use explicit fields, not a global `Any` map or service locator.

Use semantic enums for meaningful states and `Option` when absence matters. Do not create independent copies of editor text, dirty state, cursor offsets, or viewport state.

The test-only `ExampleFeatureState` in `test_utils/example_feature.rs` demonstrates the composition pattern without adding a production placeholder feature.

## 3. Register semantic commands

Give each action a stable `CommandId`, description, and handler:

```rust
pub fn commands() -> Vec<Command> {
    vec![Command::feature(
        CommandId("example.increment"),
        "increment example",
        handle_command,
    )]
}
```

Add the function to the provider list in `CommandRegistry::builtin`. The registry iterates every provider, inserts the returned commands, and validates duplicate IDs once; feature modules do not need to mutate the registry or return `Result`. Use direct `CommandRegistry` registration only for custom composition and tests.

The handler receives `&mut Model` and returns an optional effect. Keep physical keys out of the handler: configured direct chords and built-in leader sequences resolve to the same command ID. A command that opens documents can use `Command::document` instead; normal invocation then injects the shared `DocumentFactory`, as with Explorer's `open_selected`, without a feature-specific message or manager arm.

### General modal actions

Use `GeneralAction` for common modal behavior instead of creating feature-specific `my_feature_next`, `my_feature_previous`, `my_feature_activate`, or `my_feature_back` key bindings:

| Physical input | Published action |
| --- | --- |
| Down / Ctrl-N | `GeneralAction::Next` |
| Up / Ctrl-P | `GeneralAction::Previous` |
| Enter | `GeneralAction::Activate` |
| Escape | `GeneralAction::Back` |

The shared keyboard policy publishes these actions without per-feature string bindings. `GeneralActionDispatcher` selects a registered subscription from the active `Context`; it has no concrete feature dependencies. Each feature exposes `general_action_subscriptions()` and implements `handle_general_action` directly on its workflow. `composition/actions.rs` assembles those subscriptions and rejects duplicate contexts. Do not translate a published action back into a feature-specific command ID. Both paths may call the same domain helper, as theme application does, but their input identities remain distinct.

Backspace is deliberately excluded: it remains `TextInputEvent::DeleteBackward` through `TextInputRegistry`, not a feature command. Direct custom commands keep their own bindings, and an explicit Ctrl-N/P binding takes precedence over the navigation alias.

- Preserve existing IDs when renaming behavior.
- Use feature-specific prefixes for new IDs.
- Let duplicate registrations and duplicate chords fail at startup.

### Shared text-input capability

Register unbound text input once in `TextInputRegistry::builtin` and consume `Message::TextInput(TextInputEvent)`; do not add feature-specific character messages or physical-key handlers.

- `TextInputHandler::Insert` is for character-only prefix parsers. It accepts only `Insert(char)`.
- `TextInputHandler::Edit` opts into the full semantic editor: insertion, Backspace, cursor movement, line-start/end movement, and delete-to-line-start.
- `TextInputKeymap` translates physical chords independently of features. `TerminalTextInputKeymap` supplies arrows, Backspace, printable input, Ctrl-A (`LineStart`), Ctrl-E (`LineEnd`), and Ctrl-U (`DeleteToLineStart`).
- `TextInputResolver` composes the keymap with context acceptance inside the ordered input-resolver chain. Direct bindings resolve first, so Normal-mode Ctrl-U can remain page-scroll.
- Full `Edit` inputs also accept atomic `TextInputEvent::Paste` from terminal bracketed paste and `GeneralAction::Paste` from Ctrl-V. `capabilities::paste` owns clipboard revisions and completion data; feature targets decide single-line versus multiline policy. Character-only prefix handlers do not implicitly accept pasted content.
- Large-paste markers are display projections only. Views call `value()`, while Agent submission calls `expanded_value()` to recover complete bounded source text. `Ctrl-O` toggles the latest marker, and marker deletion is atomic.
- Features react to `content_changed()` and never implement cursor arithmetic or terminal key matching themselves.

For an editable popup, store the shared `TextInput` component. Rendering defaults to one line with horizontal scrolling. A wrap-aware dialog should opt into `TextFlow::Wrapped`, use `TextInput::measure` for preferred height, and use the shared `AutoHeight` policy for size clamps and reserved content. Parents own rectangle placement; features do not duplicate wrap, cursor geometry, or auto-height formulas. The main editor's independent wrap toggle is `Space u w`; do not reuse it to change popup input policies.

## 4. Keep updates pure

An update should only change state and optionally return an effect. It must not:

- Read or write the filesystem directly.
- Spawn Tokio tasks.
- Query the terminal.
- Render widgets as a side effect.
- Mutate another feature's private state directly.

Cross-feature behavior goes through semantic commands or existing capabilities such as `document::open_file`, `buffer::start_save`, or `buffer::reveal_buffer`.

## 5. Use `FeatureEffect` for background work

Implement `FeatureEffect::perform` to return a completion `Message`. The default `execute` runs on the blocking pool and sends the completion through the existing channel.

```rust
impl FeatureEffect for ExampleEffect {
    fn perform(self: Box<Self>) -> Message {
        Message::completion(ExampleCompletion)
    }
}

impl Completion for ExampleCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        // Apply the typed result through the owning feature's normal update path.
        None
    }
}
```

Return the request from update with `Effect::feature(request)`. `Message::completion` and `FeatureCompletion` carry a typed result back to its owner through one generic shell arm; do not add a feature-specific completion message or `MessageManager` match arm. The completion implementation owns its success, error, and follow-up-effect policy.

Override `execute` only when the work needs different scheduling, such as async save or main-thread construction of non-`Send` Helix values. Preserve request IDs, buffer IDs, and revisions so stale completions cannot replace newer state. The runtime must not gain a feature-specific effect arm.

## 6. Contribute UI through `UiRegistry`

Choose the smallest suitable contribution:

- `register_panel(PanelSlot::..., render)` for a shell panel slot.
- `register_status(StatusSlot::..., render)` for status content.
- `register_overlay(id, provider)` for conditional popup content.
- `register_editor_overlay(id, provider)` for decorations over the active editor's visible text. The renderer receives the existing snapshot and resolved text rectangle; it must not rescan the document or mutate state.

An overlay provider returns `None` while hidden and an `OverlayContribution` while visible. The contribution includes a semantic kind, placement, and render function. The shell computes all rectangles, orders hints before modals, and suppresses the editor cursor whenever an overlay is present. An input overlay can use `with_cursor` to provide its own terminal cursor; only the topmost overlay may do so. Use the shared `TextInput` component for bordered single-line input, Unicode display-width calculation, and horizontal cursor-following.

Components receive resolved state/style props and do not:

- Compute global page layout.
- Control input contexts or modal precedence.
- Perform I/O or spawn effects during rendering.
- Query terminal capabilities directly.

Use concrete components and small render adapters; do not force every widget into a trait object.

## 7. Register at the composition root

Built-in registrations live in one composition path. A feature may add its own `register` function to group related commands and UI contributions, as the test-only example does.

The runtime and unrelated feature modules should not need edits. Adding a registration is allowed; adding feature-specific branches to central coordinators is not the goal.

Keep panel/status slots and overlay IDs unique. Treat duplicates as startup errors with actionable messages rather than silently replacing an existing contribution.

## 8. Preserve editor invariants

Every feature must retain:

- Always-on automatic save for modified file-backed buffers.
- Stable `BufferId` and revision-aware completion handling.
- UTF-8, regular-file-only document opening.
- Main-thread construction of non-`Send` Helix documents.
- One terminal owner and one application event/update loop.
- Shell-owned focus, modal precedence, layout, and cursor policy.
- Use `ActiveEditor` for active-document navigation/viewport/editing. Do not add feature-specific policy or key handling to `EditorSession`.

Unattended edits must name an explicit buffer and expected revision; active-buffer UI commands are not an agent-safe mutation API. The implemented contract is documented in [Agent tools](agent-tools.md).

## 9. Required tests

Include the closest practical set:

- State transitions and boundary conditions.
- Command registration and handler behavior.
- Effect execution and completion routing.
- Duplicate commands, slots, overlay IDs, and key chords.
- Stale request/revision completion rejection.
- Popup visibility, placement, and cursor suppression.
- Narrow terminals, Unicode, and empty states when applicable.
- Existing end-to-end behavior when touching shared capabilities.

The M6 proof is `feature_works_through_command_effect_and_ui_registration_only`: it registers typed state, a command, a popup, and an effect, then verifies rendering and completion without changing runtime dispatch.

## 10. Avoid premature abstraction

Free functions are sufficient for many features. Introduce a narrow context struct only when a `Model` parameter obscures real dependencies. Introduce a trait when substitution, testing isolation, or an external boundary needs it—not merely because a feature exists.

Do not add a fat `Feature` interface, a native dynamic-library ABI, or an external plugin host to solve an internal feature-registration problem.
