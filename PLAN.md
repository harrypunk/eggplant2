# Eggplant first-edition plan

Last updated: 2026-11-29
Current baseline: M10–M19 are complete; M20 targets bounded Agent command execution and M21 targets atomic, collapsed paste composition.

## Purpose

The first edition is a small Linux editor with an explorer, multiple buffers, simplified Vim-inspired editing, and safe persistence. It establishes the application/editor boundaries needed for future AI workflows without implementing AI features yet.

Detailed architecture and save semantics live in [Editor design with Helix and Elm](docs/editor-design.md). This file tracks implementation progress and the next reviewable milestones.

## Current state

**The running application now accepts an optional file or folder path.** File and missing-file startup open an editable buffer; folder startup initializes a workspace and focuses the explorer without creating a buffer. `EditorSession` now supports owned asynchronous save requests and revision-aware completion, including stale-save and untitled-buffer handling. Accepted edits automatically execute non-blocking save effects and apply completion messages through the application loop. Close/quit saves dirty buffers and waits for in-flight writes, completing only after successful persistence; failures keep the current state open. Auto-save runs after Normal-mode edits and when leaving Insert, with no manual Save command or timer configuration. The workspace root is fixed after startup. The explorer renders a flattened filesystem tree with selection, file opening, `h`/`l` fold/unfold, Enter to unfold folders, refresh, and `Space e` visibility toggling. Normal and Explorer contexts support logical editor/explorer focus movement with `Ctrl-H`/`Ctrl-L`; `Ctrl-J`/`Ctrl-K` are reserved for future vertical panes. Expansion changes only visible tree entries, never the workspace root. Root and nested `.gitignore` files plus built-in `.git`, `node_modules`, and `__pycache__` entries are ignored by default, and Explorer-context `Shift-I` toggles all ignored entries. `Space f f` opens a background-scanned fuzzy file picker with query/results, ranked matching, and capped UTF-8 text previews. Explorer failures appear in a shared bottom status bar, and focused panels use a double border.

### Completed

- [x] Initial Ratatui shell with explorer/editor/tools layout.
- [x] Elm-style event → message → update → view loop.
- [x] Config loading and validated context-specific keymaps.
- [x] Key parsing with Ctrl/Alt/Shift modifiers.
- [x] Editor architecture documented, including empty-folder state and save design.
- [x] Standalone Helix `Document + View` spike:
  - In-memory and file-backed documents.
  - Transactions, undo, cursor-following, and asynchronous file save.
  - Confirmed that Eggplant must own buffer IDs because standalone Helix documents do not receive distinct IDs.
- [x] `EditorSession` foundation:
  - Stable `BufferId` and multiple buffers.
  - Optional active view and valid empty state.
  - File opening with canonical-path deduplication.
  - Buffer activation and modified-buffer close rejection.
  - Cursor/scroll preservation across buffer switches.
- [x] Basic editing operations:
  - Normal/Insert mode ownership.
  - Left/right/up/down movement.
  - Text insertion and grapheme-aware Backspace.
  - Insert-session history grouping, undo, and redo.
- [x] Read-only `EditorSnapshot` for rendering without exposing Helix internals.
- [x] Ratatui buffer rendering, visible-line limits, horizontal scrolling, and empty state.
- [x] Absolute line numbers with document-width gutters and aligned viewport/cursor calculations.
- [x] Helix-backed exact syntax highlighting with layered scopes and shared semantic UI themes in editor and picker previews.
- [x] Built-in `default`, `tokyonight`, and `catppuccin_mocha` themes using resolved styles and curated Helix-compatible resources, with a `Space u t` selection popup.
- [x] TUI model integration and input-driven editing messages.
- [x] Initial/terminal resize propagation and focus-aware cursor placement.
- [x] Optional startup file/folder path with pre-terminal initialization and startup tests.
- [x] Bottom mode status bar and explorer/editor layout with the tools panel hidden.
- [x] Explorer directory loading, directories-first sorting, selection, and list rendering.
- [x] Explorer navigation, file opening, path deduplication, and editor/explorer focus switching.
- [x] Fixed-root filesystem tree with fold/unfold, nested visible entries, and explicit refresh.
- [x] Root/nested `.gitignore` and common built-in ignore filtering with an Explorer-context `Shift-I` visibility toggle.
- [x] `Space f f` / `Space Space` file picker with fast top-level startup, on-demand recursive search, persistent entry cache, Nucleo ranking, and shared read-only viewport previews.
- [x] Unified text-only document opening with canonical-path explorer reveal, ancestor expansion, and selection.
- [x] Background document opening with single-read syntax preparation and stale-completion protection.
- [x] Shared status/error bar and focus-aware panel borders.
- [x] Revision-aware `EditorSession` save requests/completion with in-flight edit and untitled-buffer tests.
- [x] Automatic save after edits/Insert exit through spawned effects and completion messages with status feedback.
- [x] Save-before-close/quit with deferred actions, serial dirty-buffer saves, and in-flight lifecycle tracking.
- [x] `Space b n`/`Space b p` buffer cycling with outgoing dirty-buffer auto-save and explorer synchronization.
- [x] Editor-top buffer tabs with active/dirty styling and a borderless editor.
- [x] Focus-loss auto-save without changing editor mode or focus.
- [x] Built-in Space leader with bottom-right key hints for quit, buffer switching, and file visibility.
- [x] Workspace tests and Clippy with warnings denied.

### Current default commands

The complete context/action/binding table lives in [Key input, sequences, and hints](docs/key-input.md). See `config.example.toml` for configurable action names. Leader sequences are built-in. Custom `[keymap]` entries merge with built-in defaults by context and action, so users only need to specify overrides. Explicit unbinding remains a separate feature.

### Known gaps and limitations

- Split views and Save As are not implemented; explorer file creation and agent `create` are available.
- Explicit keymap unbinding and advanced rule editing are not implemented; custom entries otherwise merge with defaults.
- Agent tools remain limited to bounded `read`/`grep` and revision-safe `edit`/`write`/`create`; shell, multi-file patches, LSP workspace edits, and Git mutations are deferred.
- Retry lifecycle, visible scheduling, and failed-turn recovery after partial output are implemented in M14.
- Context compaction retains summary + recent whole turns; raw transcript/tool history remains available for diagnostics and restart restoration.

## Roadmap

Each milestone should remain small enough to review independently. Update this file when scope or completion status changes.

### Milestone 1: Open a real path at startup

**Goal:** make the running app display an actual file or an empty-folder workspace.

- [x] Accept an optional startup path using the smallest appropriate CLI handling.
- [x] Opening a file creates/activates its file-backed buffer.
- [x] Opening a folder initializes workspace/explorer state without creating a buffer.
- [x] No path starts with the explicit empty state.
- [x] Startup/open errors restore the terminal and report clearly.
- [x] Add file, folder, missing-path, and no-path tests.

**Exit criteria:** `cargo run -p eggplant -- <file>` displays and edits the file; `<folder>` shows an explorer with no active document.

### Milestone 2: Functional explorer and focus workflow

**Goal:** open files without relying on startup arguments.

- [x] Load immediate directory entries, sort directories first, and model selection/empty states.
- [x] Surface in-app directory loading errors through the shared status model.
- [x] Fold/unfold directories in a visible tree without changing the fixed workspace root.
- [x] Navigate entries and open the selected file through application messages/effects.
- [x] Switch focus between explorer and editor with configured commands.
- [x] Opening an already-open file activates its existing buffer.
- [x] Refresh directories after relevant filesystem changes or on explicit request.
- [x] Render sorted entries and the selected row with Ratatui.
- [x] Render focus and in-app filesystem errors.
- [x] Add temporary-directory and `TestBackend` tests for the initial directory listing.
- [x] Add navigation/open/focus integration tests.

**Exit criteria:** start with a folder, navigate the explorer, open a file, edit it, and return to the explorer without losing buffer state.

### Milestone 3: Production save and dirty-buffer safety

**Goal:** provide one correct automatic save path and safe close/quit behavior.

- [x] Add `EditorSession` save support using stable buffer IDs and document revisions.
- [x] Execute Helix save futures through the application effect/runtime boundary.
- [x] Apply `set_last_saved_revision` on successful completion.
- [x] Keep edits made during an in-flight save dirty.
- [x] Auto-save after Normal-mode content changes and when leaving Insert; no manual command.
- [x] Add a small status/error model and display open/save failures.
- [x] Save before close/quit for dirty, untitled, saving, and failed-save buffers; never auto-discard.
- [x] Test core save success, stale completion, and untitled-buffer failure.
- [x] Test application save failures and close/quit safety.

**Exit criteria:** open → edit → automatic save → reopen verifies persisted content, and failed/stale saves cannot silently lose or clean newer edits.

### Milestone 4: Auto-save and multiple-buffer workflows

**Goal:** implement the documented modern persistence behavior and make existing multi-buffer support reachable.

- [x] Auto-save dirty file-backed buffers after edits; never auto-write untitled buffers.
- [x] Save on buffer switch and clean exit.
- [x] Save on terminal focus loss without changing mode or focus.
- [x] Allow at most one in-flight save per buffer and start a follow-up for newer edits.
- [x] Expose buffer switching and safe closing through commands/UI.
- [x] Preserve cursor/scroll state and surface save failures across switches.
- [x] Test untitled behavior, in-flight edits, buffer switching, and exit flushing.
- [x] Test terminal focus-loss saving.

**Exit criteria:** normal editing persists automatically, and switching/closing buffers never silently discards changes.

### Milestone 5: First-edition hardening and review

**Goal:** make the narrow feature set reliable rather than expanding scope.

- [x] Finalize the first-edition command table and update `config.example.toml`.
- [x] Test narrow terminals, resize, Unicode/graphemes, wide characters, horizontal scrolling, and empty documents.
- [x] Test large files, permissions, missing files, external modification handling, and save failures.
- [x] Harden terminal cleanup paths and test clean shutdown with pending saves.
- [x] Execute the real-terminal panic/restoration checks in `docs/smoke-test.md`.
- [x] Run an end-to-end explorer → open → edit → automatic save → switch/close test suite.
- [x] Review public editor/application APIs against future AI command use without implementing agents.
- [x] Update README, editor design, and this plan to match actual behavior.

**Exit criteria:** the definition of done below is covered by tests and a documented Linux smoke test.

## First-edition definition of done

The first edition is complete when a user can, on Linux:

1. Start with no path, a file, or a folder.
2. Navigate the explorer and open files without duplicate buffers.
3. Move, insert, delete, undo, and redo using the documented simplified keymap.
4. Switch and safely close multiple buffers while retaining cursor/scroll state.
5. Rely on revision-safe automatic saving after edits and before close/quit.
6. See actionable open/save/filesystem errors without terminal corruption or silent data loss.
7. Resize the terminal and work with ordinary Unicode text predictably.
8. Run the complete workspace test suite and documented smoke tests successfully.

## Second edition: sustainable feature growth

### Milestone 6: Feature architecture and command platform

**Goal:** add application features through registered modules and explicit contribution points instead of growing `MessageManager`, the global message/keymap parser, runtime effect matching, and page conditionals for every feature. Establish the internal extension contract before considering a third-party plugin runtime.

This is not a promise that new code requires zero wiring. A new feature may be registered explicitly at the composition root; domain coordinators and unrelated features must not need modification. Prefer explicit typed state over a global `Any` map, and introduce abstractions only when a migration or new feature demonstrates their need.

#### Architecture rules

- A feature owns its state, semantic commands/messages, update logic, effects, components, and tests.
- The application shell owns lifecycle, focus/modal precedence, layout slots, command/effect registration, and shared editor/filesystem capabilities.
- Commands have stable IDs such as `editor.undo`, `file.open`, and `theme.select`. Configured keys and built-in leader sequences both resolve command IDs; adding a command must not require another arm in `parse_message` or the leader update match.
- Updates remain pure. Feature-owned effect handlers are registered at the runtime boundary rather than adding every request type to one central `Effect` match.
- Pages continue to own layout and modal precedence. Features contribute panels, popups, or status items through explicit slots; they do not perform rendering-side I/O or take over the terminal.
- Preserve the existing editor boundary: stable `BufferId`/revision checks, main-thread construction of non-`Send` Helix documents, text-only file acceptance, and always-on auto-save are core invariants, not feature options.

#### Work items

- [x] Record the current shell/feature responsibilities and command/effect contribution contract in [Second-edition feature architecture](docs/feature-architecture.md) before moving code.
- [x] Introduce a command registry with stable IDs, metadata, and compatibility message handlers. Migrate direct key bindings and built-in leader menus to shared resolution and detect registration/binding conflicts at startup.
- [x] Migrate the theme picker end-to-end as the first small feature: owned state/update, feature command handler, popup component, and colocated tests.
- [x] Migrate the file picker as the effect-rich proof: scanning/filtering/preview/open behavior uses feature-owned effect objects and completion routing without central picker-specific runtime arms.
- [x] Migrate buffer switching and shared dirty-save/explorer-reveal capabilities into a buffer feature with colocated tests.
- [x] Migrate Insert-mode, movement, editing, and history commands into an editing feature with colocated tests.
- [x] Migrate explorer selection, expansion, refresh, and ignore commands into the explorer module with colocated tests.
- [x] Migrate quit, close-buffer, deferred lifecycle actions, and save completion into a lifecycle feature with colocated tests.
- [x] Extract document-open request/completion capabilities with colocated stale-completion and rejected-file tests.
- [x] Migrate explorer visibility and logical focus commands into a focus feature with colocated tests.
- [x] Migrate the remaining file-picker commands and completion coordination into the file-picker feature. `MessageManager` is now a small application coordinator rather than a growing feature match.
- [x] Replace centralized feature conditionals in pages with explicit panel/popup/status contribution points while keeping focus, cursor hiding, and modal precedence shell-owned.
- [x] Add a test-only example feature proving that command, state/update, popup, and effect contributions work through registration without changes to unrelated domain modules or runtime dispatch.
- [x] Document a feature-authoring checklist: registration, commands/keymaps, effects/completions, UI slots, errors, capabilities, and required tests.

**Exit criteria:** existing user behavior and regression tests remain intact; central update, keymap parsing, and runtime dispatch contain no growing per-feature command/effect matches; a new example feature works through composition-root registration alone; panel/popup/status contributions preserve shell-owned focus and modal rules. Dynamic themes and third-party extension hosts are not part of M6.

## Third edition: core editing workflows

### Milestone 7: Editing workflows, buffer/project grep, and external buffer sync

**Status: complete (2026-11-14).**

**Goal:** deliver frequently used editing features through M6's command/effect/UI contribution boundaries. Finish M6 before starting these slices; no dynamic-theme or third-party-plugin work is a prerequisite.

#### M7.1 — Page-scroll

- [x] Finalize `page_scroll_down`/`page_scroll_up` with `Ctrl-F`/`Ctrl-U` and configurable `[features.page_scroll] step` percentages.
- [x] Add feature-owned page-scroll commands that preserve the desired cursor column and keep the cursor visible while clamping to document boundaries.
- [x] Reuse the shared Helix/Eggplant viewport policy; no render-time state mutation or independent offset calculation.
- [x] Test empty documents, documents shorter than a page, first/last pages, narrow terminals, resize, and wide Unicode text.

**Exit criteria:** configurable percentage-based scrolling works with the existing cursor and viewport, without changing auto-save, editing history, or focus behavior.

#### M7.2 — Current-buffer visible jump

Start with a two-character, Leap-style jump limited to the active buffer's visible snapshot. Workspace-wide grep remains a separate later feature.

- [x] Start with `Space s j`, accept a smart-case two-character pattern, assign one-key labels for up to 26 matches or two-key labels above that, and jump when a complete label is entered.
- [x] Add Normal-mode `s` as a direct route to the same semantic jump command.
- [x] Highlight the character following each visible smart-case match immediately after the first typed character through the model-free `VisibleJumpView` matching interface.
- [x] Keep pattern, label, targets, and active-buffer identity in the `buffer_jump` extension; use generic absolute cursor navigation only on acceptance.
- [x] Register text input, prompt UI, and editor-label overlays without feature-specific message/runtime/page dispatch.
- [x] Dim visible text while labels are active; Escape cancels without movement and Backspace edits the current input.
- [x] Test no matches, Unicode display columns, horizontal clipping, narrow resize, accept/cancel, and cursor/dimming behavior.

**Exit criteria:** users can jump to any labeled match in the current visible viewport without scanning offscreen text, changing the document, or adding jump policy to the editor core.

#### M7.3 — Current-buffer live grep

- [x] Use the pinned LAN ripgrep `grep-regex`/`grep-searcher` crates so current and future project search share the same matching/searching foundation.
- [x] Open a picker-style extension with `Space s c`; provide a shared text input with cursor, smart-case regex results, match-centered syntax-highlighted context preview, yellow match blocks, and a selected preview-line style.
- [x] Search an immutable active-buffer text snapshot in a revisioned blocking effect and return results through typed `FeatureCompletion` routing.
- [x] Reject stale query and document revisions; support Up/Down selection, Enter to jump to the match line, and Escape to cancel without movement.
- [x] Test smart case, Unicode, invalid regexes, stale completions, preview context, and the leader/search/selection/jump workflow.

**Exit criteria:** live grep searches current in-memory buffer text without filesystem access or blocking terminal input, while extension-owned state/effects/UI preserve document and cursor invariants.

#### M7.4 — Project live grep

- [x] Reuse the shared ripgrep `TextSearcher`, workspace ignore traversal, and regular-file/NUL-free UTF-8 acceptance rules; compile each query once and search in a blocking effect.
- [x] Open with `Space s p`; show path/line results with yellow match blocks and selected syntax-highlighted file previews using the shared picker layout and input cursor.
- [x] Route search and preview completions through typed `FeatureCompletion`, with independent query/preview revisions and a 1,000-result cap.
- [x] Open the selected file through generic `document::open_file_at` and move to its match line after safe insertion; close/cancel without project-specific shell dispatch.
- [x] Test workspace ignore/binary rules, invalid regexes, stale query/preview completions, syntax/match highlighting, and the leader/search/preview/open workflow.

**Exit criteria:** users can live-search fixed-workspace files and open a selected match without blocking terminal input, bypassing file acceptance rules, or adding project-grep policy to central dispatch.

#### M7.5 — External buffer synchronization

- [x] Watch the fixed workspace or initial file's parent with `notify` and forward create/modify events as ordinary messages.
- [x] Reuse background document preparation for changed open files; check buffer identity/version and dirty/save state before applying a Helix diff reload.
- [x] Reload clean buffers with valid cursor/history/syntax state; preserve dirty buffers, active saves, and missing-file contents without changing auto-save behavior.
- [x] Test clean/same-content reloads, dirty conflicts, deletion, stale completions, watcher event filtering, and the message/effect workflow.

**Exit criteria:** external tools update clean open buffers automatically without user save/reload commands, while local edits and save conflict protections remain intact.

#### M7.6 — Common word motions

- [x] Document cursor-only selection semantics and exclude operators, counts, Visual mode, and inner/around-object grammar.
- [x] Add Normal-mode `w`, `b`, and `e` for next word start, previous word start, and next word end through semantic editing commands.
- [x] Use Helix word primitives and collapse motion results to cursor points without modifying text; retain Helix's Unicode and line-ending boundary policy.
- [x] Test empty documents, Unicode, repeated motion, document boundaries, and command-level cursor behavior.

**Exit criteria:** common word motions work predictably with the existing single-cursor editor, without introducing a selection/operator system or a parallel text-object implementation.

### Milestone 7 review rule

Implement and review M7.1, M7.2, M7.3, M7.4, M7.5, and M7.6 independently. If text-object semantics require a larger selection-model change, stop and document it before adding operators or visual-mode behavior.

### Milestone 8: Common editing workflows

**Status: complete (2026-11-14).**

**Goal:** add frequent navigation and insert workflows through the existing editor/session, command, input-context, and status/UI boundaries. Keep the implementation Vim-inspired, not a general Vim compatibility project.

#### M8.1 — Counted `gg`/`G` and visible pending input

**Status: complete (2026-11-14).**

- [x] Support `gg` to the first line and `G` to the last line; an optional count selects that one-based line for either command.
- [x] Accept counts beginning with `1`–`9` and continuing with any digit. Only `gg`/`G` accept a count: forms such as `3w`, `2j`, and counted operators are unsupported. Keep existing word motions limited to the common, uncounted `w`/`b`/`e`; do not add a general count/operator grammar.
- [x] Move to the target line's first non-blank character, falling back to column zero for blank lines, clamp out-of-range lines to document boundaries, and keep the cursor visible.
- [x] Show the active count and pending `g` prefix in the status bar as transient input, separate from persistent save/error messages. Clear it on completion, Escape, or an invalid sequence; invalid input must not edit or move unexpectedly.
- [x] Test empty/single-line documents, blank lines, Unicode, repeated digits, out-of-range counts, cancellation, invalid keys, viewport scrolling, and status cleanup.

#### M8.2 — `zz`/`zt`/`zb` viewport alignment

**Status: complete (2026-11-14).**

- [x] `zz` centers the cursor line, `zt` aligns it to the top, and `zb` aligns it to the bottom of the visible editor viewport.
- [x] Reuse the shared Helix visual-viewport policy; change only the viewport while preserving the cursor, selection, text, revision, and dirty/save state.
- [x] Reuse M8.1's transient pending-input display for `z`, with the same completion/Escape/invalid-key cleanup.
- [x] Clamp alignment at document start/end and test short documents, first/last lines, narrow/empty viewports, Unicode/visual rows, and resize.

#### M8.3 — Common insert variants

**Status: complete (2026-11-14).**

- [x] Keep existing `i`; add `a` after the current grapheme, `A` at line end, and `I` at the first non-blank character of the current line.
- [x] Add `o`/`O` to insert an indented empty line below/above the current line and enter Insert mode. Use Helix's indentation/transaction primitives where useful and keep behavior predictable on blank or empty lines.
- [x] Route open-line edits through the existing transaction, dirty-revision, auto-save, and undo paths; subsequent typing remains in the same Insert session/history group.
- [x] Test empty documents, blank lines, first/last lines, Unicode/grapheme boundaries, indentation, undo/redo, and auto-save without adding a manual Save workflow.

#### M8.4 — Line start/end with `0`/`$`

**Status: complete (2026-11-14).**

- [x] `0` moves to column zero and `$` moves to the final grapheme before the line ending; empty lines use column zero.
- [x] Keep these as cursor-only Normal-mode motions with existing viewport following and no text/revision/dirty-state changes.
- [x] Keep count parsing unambiguous: `0` invokes line start when no count is active, while digits after a count has started continue that count.
- [x] Reuse the same motions to extend the selection after M8.5; test empty/blank lines, Unicode/graphemes, first/last lines, and count interaction.

#### M8.5 — Characterwise and linewise Visual selection

**Status: complete (2026-11-14).**

- [x] Add `v` in Normal mode to start a characterwise selection anchored at the current cursor. Existing movement commands extend the primary selection while in Visual mode.
- [x] Add `V` for linewise Visual selection, covering the current line and any existing line ending. Existing motions extend whole target lines in either direction without changing text.
- [x] Render the selection with the existing theme selection style, show `VISUAL` in the status bar, and keep the moving cursor visible in both selection directions.
- [x] Escape returns to Normal mode and collapses the selection at the current cursor without changing text. Reuse existing movement adapters with explicit move/extend behavior rather than duplicating motion rules.
- [x] Test empty documents, Unicode/graphemes, forward/backward selection, direction reversal, line crossings, viewport scrolling, mode display, and cancellation.
- [x] Use Visual mode for selections larger than the supported word/line motions instead of expanding the text-object motion catalog. Keep Visual-mode operators, clipboard/register integration, and other selection grammars for separate slices.

#### M8.6 — Delete/change with `x`/`d`/`dd`/`dw`/`c`/`cc`/`cw`

**Status: complete (2026-11-15).**

- [x] In Visual mode, `x` and `d` delete the characterwise selection, while `c` deletes it and enters Insert mode at the selection start.
- [x] In Normal mode, `x` deletes the grapheme under the cursor, `dd` deletes the current line, and `cc` clears the current line and enters Insert mode using the established indentation policy. `dw`/`cw` delete from the cursor to the existing next-word-start boundary, with `cw` entering Insert.
- [x] Normal `d` and `c` wait specifically for the matching second `d`/`c` or `w`; show the pending key through M8.1's transient status display and clear it on completion, Escape, or invalid input. Do not add any other operator-motion combinations or a general operator grammar.
- [x] Route every deletion/change through the existing transaction, undo/redo, dirty-revision, viewport, and auto-save paths. Each command is one undoable edit; M8.7 centralizes register/clipboard synchronization rather than duplicating it in each command.
- [x] Test empty documents, empty selections, Unicode/graphemes, first/last lines, line-ending boundaries, pending-key cancellation, Insert entry, undo/redo, and auto-save.

#### M8.7 — Yank and automatic system clipboard synchronization

**Status: complete (2026-11-14).**

- [x] Add Visual `y` to yank the characterwise selection and return to Normal mode, and Normal `yy` to yank the current line including its line-ending semantics. Pending Normal `y` uses the shared transient status display and cancellation rules.
- [x] Maintain one automatic unnamed register for Visual/Normal yanks and accepted M8.6 deletes/changes. Users never select a register or manage a low-level clipboard command.
- [x] Mirror the unnamed register to the system clipboard through a shared background-capability adapter, reusing Helix clipboard support where practical. Clipboard failure leaves the internal register successful and reports a concise non-blocking status; it must not change text or interrupt the workflow.
- [x] Yanks never modify text, dirty state, or revision and therefore do not trigger auto-save. Test visual/line yanks, delete/change register updates, pending-key cancellation, Unicode, empty selections, and clipboard-unavailable fallback.
- [x] Keep paste commands, named/register selection, macros, and register UIs as separate work.

### Milestone 8 review rule

Implement and review M8.1–M8.7 independently. Update the current keymap table only as each binding becomes available. Eggplant exposes exactly one cursor and one selection; Helix's internal multi-selection support must not be used to create user-facing multi-cursor behavior. Counts are accepted only by `gg`/`G`; existing `w`/`b`/`e` and all other motions are uncounted. General operator-motion grammar, macros, named/register-selection workflows, additional text-object motion catalogs, and complete Vim/Helix compatibility remain outside M8.

### Milestone 9: Common Git workflows

**Status: complete.**

**Goal:** support common Git diffs, changed files, history, commits, and fast-forward-only merges through one focused `features/vcs/` extension and a narrow Git capability. Reuse `helix-vcs` and its optional Gitoxide backend rather than adding another VCS implementation or a Jujutsu adapter. Keep Git policy outside `EditorSession`, which retains buffer, text, revision, and persistence ownership.

#### Shared constraints

- Enable and evaluate `helix-vcs/git` for HEAD lookup and diff-base loading, with direct Gitoxide status/history APIs where richer staged/unstaged information is required. Reuse `DiffHandle` for in-memory buffer diffs. Implement index writes and unified diff generation directly with Gitoxide, including filtered worktree-to-blob conversion and locked index writes; do not add `libgit2`, a second VCS library, or a runtime Git CLI dependency.
- `helix-vcs` does not expose history, commit, or merge orchestration. Spike the corresponding Gitoxide APIs before each write slice. If an operation cannot be implemented with clear, safe semantics, stop and narrow scope rather than emulating Git incorrectly.
- Run repository work in background feature effects with request generations. Rendering and input handling never wait for Git, and stale results cannot overwrite newer workspace/buffer state.
- Keep discovery within the fixed workspace policy. Non-repository workspaces and unavailable backends produce a neutral status rather than repeated errors.
- Coalesce refreshes after startup, saves, repository operations, and relevant external changes; never spawn repository work per render or keystroke.
- Reads are non-destructive. Commits and fast-forward merges run only through explicit user commands with clear targets and validation—never automatically after editing or saving.
- Before repository mutations, save modified file-backed buffers and wait for in-flight saves. Refuse unsafe dirty-worktree operations. After a successful mutation, reload affected clean buffers through existing revision-aware paths and report any conflict without overwriting local edits.
- Keep scope to ordinary Git repositories. Jujutsu, merge commits, rebase, conflict resolution, push/pull/fetch, remotes/credentials, hooks/signing, submodules, and destructive reset/discard workflows are outside this milestone.

#### M9.1 — Branch discovery and status-bar display

- [x] Use `helix-vcs` HEAD lookup for the fixed workspace and replace the status-bar placeholder with the branch name.
- [x] Handle detached HEAD, unborn branches, non-repositories, and backend discovery failures.
- [x] Preserve the last known value while a refresh is running and ignore stale completions.
- [x] Test normal/detached/unborn repositories, non-repositories, refresh coalescing, and stale results without blocking the UI.

#### M9.2 — Changed-file model and read-only panel

- [x] Adapt Git status into a feature-owned staged/unstaged model, including added, modified, untracked, deleted, renamed, and conflicted states where the backend exposes them.
- [x] Add dynamic staged/unstaged sections to the Git page, with real `s`/`u` stage/unstage operations, single-flight index mutations followed by authoritative status refreshes, inline `Tab` diffs, and non-mutating placeholders for future discard/commit/help workflows.
- [x] Open selected paths through the existing safe document-opening and explorer-reveal path.
- [x] Test path handling, unusual filenames, empty status, panel navigation, and safe file opening.

#### M9.3 — Active-buffer diff gutter and diff view

- [x] Load the active file's `HEAD` content in the background and compare it with the current in-memory buffer, not only the saved working-tree file.
- [x] Reuse `Document::set_diff_base`/`DiffHandle` and project line changes through editor snapshots without exposing Helix VCS types to widgets.
- [x] Add a toggleable inline diff for a selected changed file using HEAD/index/worktree blobs, with bounded output and stale-response protection.
- [x] Handle untracked files, non-repositories, buffer switches, edits during diff work, external updates, and stale completions.

#### M9.4 — Commit history

- [x] Read bounded newest-first commits through the shared Gitoxide backend and use the latest short ID and one-line subject as the Git page's HEAD reference.
- [x] Keep initial history loading off the UI thread and reject stale responses after workspace or repository changes.
- [x] Develop a separate history page with a bounded initial load, selection wrapping, and selection-following scrolling.
- [x] Add bounded 20-commit pages with an explicit `n` load-more command for larger repositories.
- [x] Display author/date summaries in history rows.
- [x] Toggle a commit's changed-file list, open its right-side detail with full hash/message, and toggle each detail file's first-parent read-only diff without changing the working tree or current branch.
- [x] Complete multi-parent, non-UTF-8 summary, pagination, and diff-navigation tests alongside those features.

#### M9.5 — Explicit commit

- [x] Commit only explicitly selected/staged changes with a user-entered message; never silently include unrelated or untracked files. The first slice supports already-staged changes rather than adding an index editor.
- [x] Validate the repository/index state, required author identity, non-empty message, and presence of staged changes before writing.
- [x] Use one explicit Gitoxide commit operation and surface failures without changing buffers or reporting false success. Hooks and signing are not claimed in this slice.
- [x] Refresh HEAD, changed files, history, and diff state after success; test clean completion, empty staging/message, missing identity, concurrent repository changes, and stale completions.

#### M9.6 — Fast-forward-only merge

- [x] Allow an explicit local target and switch to it before fast-forwarding that target to the source branch. No fetch is performed implicitly.
- [x] Require a clean validated worktree/index and refuse non-fast-forward histories, conflicts, detached/unborn states without clear semantics, or any unsafe local-change condition.
- [x] Switch HEAD to the target and advance the target ref/index/worktree through the narrow backend operation; do not create merge commits or attempt conflict resolution.
- [x] Refresh/reload repository and open-buffer state after switching to the target, and leave the repository untouched on validation or operation failure. Test target updates, already-up-to-date switches, divergent, dirty-worktree, detached-HEAD, and external-change cases.

#### M9.7 — Plain branch switching and creation

- [x] Add a separate local-branch catalog and typed checkout capability without reusing fast-forward policy or moving existing branch tips.
- [x] Preserve compatible staged, unstaged, and untracked changes; reject conflicting paths, unsupported repository/index states, and unsafe untracked/ignored collisions before mutation.
- [x] Open bottom branch actions with `b`; use `s` for existing branches and `c` for create-and-switch without overloading page-local commit/stage input.
- [x] Select a new branch's HEAD/local-branch/short-or-full-commit start point, then enter its name in a separate phase; retain errors and reject stale completions.
- [x] Share repository, explorer, and revision-aware open-buffer reconciliation after successful branch mutations without imposing merge's clean-status gate.

**Exit criteria:** users can inspect branch/status, changed files, active-buffer and commit diffs, and bounded history; switch or create local branches with compatible local changes; explicitly commit staged changes; and perform safe fast-forward-only merges. All operations reuse the Helix/Gitoxide stack, preserve editing and persistence invariants, and leave ordinary editing usable when Git is unavailable. Unsupported operations fail closed with concise feedback.

### Milestone 10: Lightweight external LSP

**Status: complete; M11 adds ordered multi-provider workflows.**

**Goal:** provide useful navigation and diagnostics through user-installed external servers without bundling language runtimes or turning Eggplant into a full IDE.

#### Shared constraints

- Ship generic protocol support and a small set of community command recipes, not server executables, Node.js, Python, downloaders, or automatic installation. An empty `languages.toml` disables language services.
- Keep provider-neutral contracts in `app::language`; keep stdio/JSON-RPC/LSP mapping in `app::lsp`. TUI features own commands, popups, notifications, and diagnostics presentation. Do not move language orchestration into `EditorSession`.
- At the M10 boundary, permit one active service with exact-spec reuse. M11 replaces that restriction with server-ID retention and provider/path queues; it is not an implicit side effect of configuration.
- Run blocking transport work outside the UI thread. Never hold a service/document mutex during blocking I/O. Bound queued text synchronization, preserve close events, terminate/reap children, and join runtime threads during teardown.
- Associate navigation with request ID, canonical path, `BufferId`, and document revision. Associate diagnostics with path, optional document version, and server generation so replaced servers cannot affect current state.
- Missing executables, malformed messages, and server failures leave normal editing available with concise non-blocking feedback.
- Use fake services and fake stdio servers for tests; no workspace test requires a community server to be installed.

#### M10.1 — Lifecycle and full-text synchronization

- [x] Implement stdio framing, JSON-RPC envelopes, initialize/initialized, request correlation, and child cleanup.
- [x] Implement full-text `didOpen`, `didChange`, and `didClose` with owned document events and versions. `didSave`, incremental synchronization, and negotiated position encodings are not claimed.
- [x] Split runtime reading/writing so diagnostics, server messages, and progress arrive concurrently with navigation.
- [x] Answer the minimal server-request subset needed by real servers, including capability registration, configuration, workspace folders, and progress creation.
- [x] Synchronize supported documents on open/edit without a navigation command; coalesce same-path text while busy and preserve every close.
- [x] Clear diagnostics on close and invalidate failed services; the next edit/navigation starts a replacement while stale failures cannot damage it.

#### M10.2 — Diagnostics and navigation

- [x] Decode severity, source, version, ranges, and UTF-16 positions into provider-neutral diagnostics.
- [x] Store complete per-path batches, ignore stale document/server generations, and clear a path on an empty batch.
- [x] Show the non-modal diagnostics side panel with `Space c l`; keep persistent diagnostics separate from transient notifications.
- [x] Add definition, references, and implementation through `Space c d`/`r`/`i` with latest-request/revision checks.
- [x] Open one result directly through `document::open_file_at`; use the shared location popup for multiple results.
- [x] Open out-of-workspace results as read-only buffers while preserving movement, selection, yanking, and further navigation.

#### M10.3 — Lifecycle feedback and protocol robustness

- [x] Report start/restart/success/failure, `window/showMessage`, and `$/progress` through existing notifications.
- [x] Preserve independent diagnostics delivery, server-request responses, and navigation in real-process tests.
- [x] Distinguish terminal runtime failure from malformed individual notifications so a live server is not restarted unnecessarily.
- [x] Cover UTF-16/non-ASCII positions, stale responses, close cleanup, crash recovery, partial frames, and missing executables.

#### M10.4 — External configuration and community defaults

- [x] Make `LanguageServerSpec` owned configuration data and inject `Arc<dyn LanguageServerRegistry>` at composition rather than calling built-ins in workflows.
- [x] Parse and validate a strict Helix-style `languages.toml` subset in UI-neutral `app::language_config` code.
- [x] Load `~/.eggplant/languages.toml` before terminal setup; a present file replaces defaults, while an empty file disables language services.
- [x] Provide external command defaults for Rust, TS/TSX, JS/JSX (`typescript-language-server`), and Python (`pyright-langserver`), with correct React language IDs.
- [x] Keep Basedpyright, Ruff, and other single-provider alternatives configurable through the same interface; test the example and composition path without launching real community tools.

**M10 exit criteria:** users can configure or use defaults for one external provider per language, synchronize full text, navigate, inspect diagnostics, and recover from process failures without weakening editing/save invariants. At the M10 boundary multiple providers were intentionally rejected; M11 enables them explicitly.

### Milestone 11: Multi-provider language workflows

**Status: M11.1 and M11.2 complete; M11.3 configuration-depth work is optional.**

**Goal:** support common combinations such as TypeScript + ESLint and Pyright/Basedpyright + Ruff while retaining M10's lightweight scope and provider-neutral interfaces.

#### M11.1 — Server-keyed ownership and diagnostic identity

- [x] Introduce a stable configured server ID separate from LSP `languageId`; key service ownership by workspace root and server ID.
- [x] Retain compatible idle services by server ID instead of sequentially replacing every language change, with child cleanup through owned service teardown.
- [x] Track the active operation's provider and key trailing entries by provider/path. A single worker may serialize operations while diagnostics remain concurrent.
- [x] Index diagnostic contributions by provider and path so an empty batch clears only that provider's entries before merged presentation.
- [x] Test independent crashes/restarts, cross-provider stale completions, close ordering, and the bounded single-worker queue.

#### M11.2 — Multiple providers per configured language

- [x] Accept ordered `language-servers` lists instead of rejecting multiple providers.
- [x] Synchronize each open document to every attached provider through provider/path queue entries; never drop closes.
- [x] Route definition/references/implementation to the first configured primary provider. Keep navigation completion latest-request/revision safe and list lint-only providers later.
- [x] Merge diagnostics from all providers while preserving path/version/source identity and existing side-panel rendering.
- [x] Add fake TypeScript + ESLint and Python + Basedpyright/Ruff open/close workflows, plus same-path provider tests for merged/empty diagnostics.

#### M11.3 — Configuration depth after routing is proven

- [ ] Add optional server initialization/configuration values and map them through the existing provider-neutral spec; do not leak JSON into TUI features.
- [ ] Consider trusted project overrides only after defining execution trust. Do not automatically execute project-specified binaries merely because a repository was opened.
- [x] Reuse compatible server processes across language IDs through stable server identity, while retaining distinct `didOpen` language IDs.
- [ ] Optionally try later providers on unsupported navigation methods; current navigation uses the configured primary.
- [ ] Reassess resource caps and real-terminal smoke tests with TypeScript + ESLint and Pyright/Basedpyright + Ruff. Tests still use fakes.

**M11 exit criteria:** a document can use multiple external providers with bounded lifecycle behavior, ordered primary-provider navigation, and correctly merged diagnostics. Unsupported features remain unsupported; no automatic installation or full-IDE feature expansion is required.

**Deferred LSP scope:** completion, hover, rename, formatting, code actions, workspace edits, incremental/didSave synchronization, negotiated position encodings, editor diagnostic annotations/counts, and diagnostics jumping require separate explicit slices. DAP/debugging remains outside this roadmap until a concrete need justifies it.

### Build-footprint note

`helix-vcs`, `helix-lsp`, and `helix-dap` are currently mandatory transitive dependencies of `helix-view`; compilation does not mean Eggplant initializes those integrations. The VCS crate's optional `git`/`gix` feature is not currently enabled; M9 enables it and reuses that same Gitoxide dependency for operations not exposed by `helix-vcs`, rather than introducing another VCS implementation. Removing LSP/DAP code from builds would require feature-gating or splitting `helix-view` in the fork/upstream and is separate from the runtime-lightweight M9/M10 work. Do not add Eggplant feature flags that misleadingly claim to remove these transitive dependencies.

### Milestone 12: Inline AI agent

**Status: M12.1–M12.8 complete. Inline chat, multi-turn OpenAI streaming, bounded read/grep, automatic writes, durable SQLite sessions, interactive finalized-session restoration, and provider context management are implemented.**

**Goal:** make agent chat and bounded coding tools a first-class inline workflow without creating a second editor, bypassing persistence, or adopting a general agent/plugin framework. Read [AI agent architecture](docs/agent.md) and [Agent tools](docs/agent-tools.md) before implementation.

#### Shared constraints

- One provider-neutral `AgentSession` drives both the inline modal popup and non-modal Agent tool panel. Hiding the popup does not cancel work.
- Learn from the small agent/provider/tool/session boundaries in the official [Pi repository](https://github.com/earendil-works/pi), without adding Pi, Node.js, its extension host, or its TUI as runtime dependencies.
- Preserve one Elm event/update/effect loop and one terminal owner. Stream ordered, run-scoped events through a focused effect adapter without provider-specific global messages.
- Keep the independently publishable `eggplant-agent` crate free of TUI, filesystem, editor, Helix, Ratatui, and provider-SDK dependencies. Frontends own presentation/effects; providers own model I/O.
- Capture explicit buffer/path/revision context at submission; never treat active-buffer UI commands as an unattended editing API.
- Model output is untrusted. Following Pi core's lack of built-in tool approval prompts, Eggplant validates and automatically executes supported `read`/`grep`/`write`/`create` calls without per-call or session approval. It never executes tool calls from a length-truncated response. Workspace/path/revision/save invariants remain mandatory.
- Tests use scripted fake providers and temporary directories; no real model, network, or credentials are build requirements.

#### M12.1 — Shared session and fake streaming UI

- [x] Document popup/panel UX, session/run identity, provider/runtime boundaries, cancellation, safety, and tool contracts.
- [x] Add feature-owned session/update state and concrete inline popup plus Agent tool-panel views using existing modal, focus, cursor, tool-content dispatch, and text-input policy; do not register a duplicate tools panel slot.
- [x] Implement a scripted fake streaming provider with ordered text deltas, completion, failure, and cancellation.
- [x] Coalesce high-frequency deltas where necessary, reject stale run events, bound transcript/output, and preserve state across popup hide/reopen.
- [x] Test narrow terminals, Unicode, modal precedence, shared panel/popup state, and ordinary editing without provider configuration.

#### M12.2 — One real streaming provider

- [x] Choose one provider through a small configuration spike; define provider/model/endpoint and environment-credential settings without persisting secrets.
- [x] Implement the narrow provider port behind the UI-neutral runtime, with concise redacted errors, explicit cancellation, and an authoritative final response. Provider failures are ordered session data, not panics or lost runs.
- [x] Prove the same session/update path with fake and real provider adapters; do not add provider branches to components or editor code.
- [x] Add a manual real-provider smoke test while keeping automated tests deterministic and offline.

#### M12.3 — Read and grep tools

- [x] Add stable tool request/result correlation and the bounded model → tool → result → model loop, with cancellation and bounded tool output rather than an arbitrary step count.
- [x] Implement workspace-scoped `read` using existing regular-file/text acceptance and owned open-buffer snapshots where current text is needed.
- [x] Implement `grep` through existing smart-case search, project traversal, ignore rules, binary rejection, and deterministic result caps; extract a public bounded core rather than calling private `search_project` as if it were a finished agent API.
- [x] Render concise tool activity/output/truncation in the shared Agent panel without leaking secrets or unbounded content.
- [x] Test path/symlink escapes, invalid arguments, Unicode, large results, cancellation, stale calls, and output limits.

#### M12.4 — Automatic revision-safe writes

- [x] Start with exact-text replacement in existing workspace files: captured open buffers use `BufferId`, canonical path, and expected revision, while closed files use path-only exact replacement through `AgentHost`; no-overwrite creation uses the shared document/save pipeline.
- [x] Execute `write`/`create` automatically without per-call/session approval, approval keys/modals, pending approval state, or approval-only diffs. Keep each `Exclusive` tool (currently `write` and `create`) as the only call in its provider round.
- [x] Define provider-neutral `ToolId`, `ToolDescriptor`, `ToolConcurrency::{Shared, Exclusive}`, and JSON Schema parameters in `eggplant-agent`. Build one TUI `ToolRegistry` containing `ReadTool`, `GrepTool`, `ExactReplacement`, and `FileCreation`; use it for both execution and injected OpenAI declarations, reject duplicate registrations and invalid/exclusive rounds, and return errors for unknown tools without name-match dispatch.
- [x] Let `AgentTool::prepare` yield immediate read/grep results or generic main-thread write/create operations. Emit `MainThreadToolRequested` with an owned continuation; on main update, `ToolExecutor`/`ToolExecutionContext` re-prepares against fresh context, executes through `AgentHost`, records the result, applies common `EditorChange` after-edit effects, captures fresh context, and resumes the provider. Preserve identity/revision/exact-text and no-overwrite checks, one undoable editor transaction, and explicit-ID save/language sync.
- [x] Report validation conflicts, cancellation, and save failure honestly; never claim an automatic rollback or unconditional save success.
- [x] Defer delete/rename, multi-file patches, shell commands, LSP workspace edits, and Git mutations to separately reviewed tools. New-file creation is implemented; delete/rename/copy remain deferred.

#### M12.5 — Scalable session persistence

**Status: complete. SeaORM SQLite is the only application storage backend. Cloud backends and backend-specific full-text search remain deferred.** See [Agent persistence](docs/agent-persistence.md).

- [x] Define provider-neutral finalized session/run/message/tool records and a narrow `SessionStore` port with startup injection before composition supplies the relational adapter.
- [x] Persist finalized messages through the existing update/effect path with session/run identity; do not make rendering wait on storage I/O.
- [x] Add a separate SeaORM SQLite adapter with versioned migrations, transactions, batched transcript reads, and keyset pagination; keep SeaORM out of `eggplant-agent`.
- [x] Normalize filter/index fields and bound result text and tool artifacts. Use backend-specific full-text implementations only behind the storage port.
- [x] Test temporary SQLite stores, truncation, locked/corrupt stores, migration failure, cancellation, and ordinary editing without a configured store.
- [x] Keep MySQL/PostgreSQL cloud deployment separate and unbundled: future adapters must preserve `SessionStore`, secret references, TLS validation, pool/timeouts, explicit migration policy, and manual deployment smoke tests. No cloud drivers or credentials are required in workspace tests.

#### M12.6 — Continuous and resumable conversations

**Status: complete.** Multi-turn provider context, headless restoration, and interactive finalized-session resume are implemented without coupling storage records to provider replay or presentation.

- [x] Project prior answered turns into new provider requests while preserving `SessionId`, advancing `RunId`, and keeping the current prompt and tool follow-ups free of duplication; do not replay thinking.
- [x] Restore finalized `SessionSnapshot`s through the `SessionStore` interface with declarative pagination, deduplicated related rows, answer-only display parts, stable session titles, and the next run identity.
- [x] Add `/new` and `/sessions` with workspace filtering, bounded selection-following rows, typed Loading/Ready/Restoring states, generation-checked completions, and originating-overlay restoration.
- [x] Reset both transcript presentations through typed `SessionChanged` outcomes; protect active runs and ignore stale loads instead of replacing newer state.
- [x] Make prompt commands composable through metadata/effect definitions and typed command identities, removing enum-owned metadata, execution matches, and per-command submission-adapter methods.
- [x] Cover multi-turn requests, tool rounds, paginated SQLite rehydration, stale restores, `/new`, picker rendering/workflows, finalization metadata, and title eviction with local fakes and temporary stores.

#### M12.7 — Session continuation polish

**Status: complete.** Startup continuation, keyset pagination, direct restore-by-ID, and restart smoke coverage are implemented. Initial sessions are strictly linear.

- [x] Restore the most recently updated finalized session for the current workspace during startup, with `/new` as the fresh-start path and no provider request while loading. Read failures start empty with a bounded storage warning rather than blocking editing.
- [x] Add keyset pagination to the recent-session picker without unbounded rendering, numeric-index selection drift, or stale completion replacement; preserve selection by `SessionId`.
- [x] Support `/restore <session-id>` through generic catalog argument policies and typed invocations, allowing explicit cross-workspace restoration without a new popup or command-specific submission parser. Missing/multiple IDs preserve the draft with usage guidance; runtime revisions reject stale direct completions.
- [x] Add restart smoke coverage proving that a restored exchange is visible and sent in the next provider request, the next `RunId` does not overwrite storage, `/new` remains independent, and startup/load failures stay recoverable.

**Initial-version boundary:** crash/in-flight recovery and durable reasoning parts remain separate follow-ups. There is no pending-approval workflow; legacy `waiting_for_approval` storage rows restore as cancelled. Branching, forking, and Pi-style session trees are not initial-version goals; sessions remain strictly linear.

#### M12.8 — Provider context management

**Status: complete.** Provider-neutral context policies, complete request measurement, Pi-style estimation, and visible omission/capacity reporting are implemented. Durable transcript history, live session state, and provider request context remain separate projections.

- [x] Introduce a narrow provider-neutral `ConversationContextPolicy` for prior answered turns, with `FullContext`, deterministic whole-turn `BoundedContext`, omission metadata, and runtime policy injection. Current-prompt handling and tool follow-up history remain unchanged.
- [x] Extend the policy boundary to complete request context, including current prompt and tool history, while preserving answer-only history and provider-specific request policies.
- [x] Add optional `TokenEstimator` and `ContextCapacity` interfaces, propagate provider metadata and measured usage into projections, and keep unknown token counts explicit. Follow-up tool history remains complete even when over capacity.
- [x] Use measured token usage and explicit model-capacity metadata to bound requests deterministically, with visible truncation/omission policy rather than silently deleting durable history or overflowing the model. Supply a production Pi-style estimator and surface omission/capacity status to the user.

**Follow-up:** M16 adds compaction after real multi-turn/tool workloads. Reasoning persistence, provider replay signatures, and compaction metadata remain independently reviewed boundaries.

**M12 exit criteria:** users can chat inline with multi-turn provider context, watch the same session in the tool panel, use bounded read/grep tools, execute revision-checked edits and no-overwrite creation automatically, and restore finalized sessions while normal editing remains usable during provider/tool failure. No arbitrary shell, autonomous sub-agent, plugin host, or automatic Git mutation is required. Persistence is an independent storage slice, not a prerequisite for provider chat.

## Fourth edition: frontend boundaries and reliable agent execution

### Milestone 13: Separate application behavior from terminal presentation

**Status: complete.** Provider-round reliability and the `crates/agent-editor` extraction are implemented. Run execution, session runtime, persistence projection, tools, and shared search/workspace capabilities have no terminal dependencies. Broader application-shell migration is deferred to M15 rather than blocking failed-turn recovery.

**Goal:** make TUI the terminal presentation/interaction adapter while `app` owns general UI-neutral capabilities and `agent-editor` owns agent/editor workflows and ports. Preserve one Elm update loop and existing behavior; do not replace the global composition root with a service locator or introduce a universal `Feature`/`Service` trait.

#### M13.1 — Resilient provider rounds

**Status: complete.**

- [x] Reject premature EOF instead of silently completing or executing queued tools.
- [x] Preserve typed transport/HTTP errors, provider codes, `x-should-retry`, and `Retry-After` metadata rather than classifying display strings.
- [x] Add pure retry budget/backoff decisions, typed classifier ports, and a cancellation-aware executor with explicit success/failure/cancelled outcomes.
- [x] Add runtime-independent wake-on-cancellation and a Tokio waiter adapter.
- [x] Retry transient failures and empty unterminated streams only before any provider event; honor bounded provider-requested delays and never duplicate partial output/tool calls.
- [x] Keep already-cancelled runs from contacting providers.

#### M13.2 — Extract agent/editor integration

**Status: complete.** The new `agent-editor` crate owns this boundary; no TUI or concrete infrastructure adapter is required by its headless tests.

- [x] Move provider rounds, run progress, and retry safety to `crates/agent-editor` behind `AgentProvider` and consumer-sized tool ports.
- [x] Move session runtime, editor context, finalized-record projection, and paginated transcript loading to `crates/agent-editor`.
- [x] Move bounded `read`/`grep`, shared smart-case text search, workspace traversal, and ignore policy out of TUI.
- [x] Keep terminal effect scheduling, the editor host adapter, prompt/dialog/panel state, keymaps, and components in TUI.
- [x] Move exact-replacement and file-creation preparation behind application-owned requests/ports; keep `Model` only as a small composition adapter and retain fresh main-update validation.
- [x] Move main-thread tool continuation into `agent-editor`, returning an owned `ToolExecutionOutcome` while TUI maps it to save/language-sync effects.

**M13 exit criteria:** agent runtime, provider rounds, tools, and persistence projection run headlessly in `agent-editor`; TUI retains terminal hosts/effects, presentation, and interaction; `app` and `agent-editor` have no Ratatui/Crossterm dependencies; existing behavior and characterization tests remain green. General shell migration is outside this milestone. No big-bang rewrite or cosmetic `Model` regrouping counts as completion.

### Milestone 14: Reliable agent tool-call lifecycle

**Status: complete.** Tool handoffs, action-oriented instructions, neutral tool-package contracts, and failed-turn recovery are implemented. Failed partial/thinking attempts remain visible and durable without entering later provider answers; retries are typed, bounded, cancellation-aware, and do not replay completed mutations. Earlier live fixes cover empty-file writes, consecutive creation, clean sessions, and restored-session edits.

**Goal:** every accepted provider round and tool handoff has an explicit, observable terminal or continuation outcome, including cancellation and infrastructure failure. Build on M13's application boundary and follow Pi's ordered lifecycle without copying its extension/session-tree machinery.

#### M14.1 — Total and observable tool handoffs

- [x] Represent tool execution with ordered, run-scoped call identity and explicit requested/running/completed transitions; preserve bounded output and current shared/exclusive concurrency rules.
- [x] Make main-thread handoff validation return typed outcomes instead of silent `Option::None` early exits. Every accepted call must produce a tool result, resume provider work, fail the run honestly, or cancel.
- [x] Separate provider retryable failures from tool validation/execution failures. Never repeat a mutation merely because its result or a later provider request failed.
- [x] Preserve fresh-context re-preparation, canonical paths, revisions, exact-match/no-overwrite checks, explicit-ID save/language sync, and stale-completion rejection.
- [x] Surface pending/running/completed tool lifecycle state in the shared transcript without putting provider or I/O types into components.
- [x] Surface retry scheduling and backoff state in both Agent surfaces without exposing provider or timer types.
- [x] Test failure at each handoff boundary, cancellation before/during/after execution, duplicate/stale events, consecutive read → write → read rounds, and save failures without false success.

#### M14.2 — Action-oriented tool invocation

**Status: complete.** Typed request serialization and the live-provider mutation/read-back smoke both passed.

- [x] Add concise provider-neutral coding-agent instructions, serialized once as a system message by the OpenAI-compatible adapter on initial and tool-continuation requests.
- [x] Instruct the model to use available tools when a prompt requests or clearly implies workspace changes, inspect before mutation, and report actual results instead of merely presenting code.
- [x] Preserve direct text answers for explanation-only questions; do not force tool invocation globally with `tool_choice=required`.
- [x] Test system-message serialization across initial/follow-up rounds and the localhost HTTP request shape.
- [x] Return corrective tool results for exclusive batches without executing their mutations; keep malformed or duplicate-call rounds terminal.
- [x] Run a live-provider smoke test demonstrating an actual create/write followed by an honest summary.

#### M14.3 — Neutral tool-package boundary

**Status: complete.** Low-level editor/application types are removed from the tool-author SPI without moving orchestration into tool packages.

- [x] Use agent-owned buffer IDs, owned text snapshots, buffer/revision bindings, and confirmed-change receipts in tool-facing contexts and outcomes.
- [x] Expose high-level workspace replacement and file-creation requests without public `ExactTextReplacement`, `EditorChange`, `BufferTextSnapshot`, or `CreateTarget` types.
- [x] Keep editor conversion, save/language effects, runtime orchestration, and persistence behind application-integrator adapters.
- [x] Verify the workspace and an external-consumer-style custom tool; defer a separate `agent-tools` crate until a real package consumer requires it.

#### M14.4 — Pi-style failed-turn recovery

**Status: complete.** Typed attempt failures, fresh retry content, durable diagnostics, and successful-only history projection are implemented and verified.

- [x] Extend retry beyond pristine rounds to failed assistant turns after partial text/thinking, while preventing duplicated visible output and provider history.
- [x] Preserve failed attempts for display/storage diagnostics but omit them from the next model projection, following Pi's recovery-attempt policy.
- [x] Keep retry budgets bounded and reset them after successful assistant rounds; preserve cancellation during provider work and backoff.
- [x] Classify premature terminal/stream failures structurally where available, keeping any textual compatibility fallback subordinate to typed provider metadata.
- [x] Prove recovery before and after tool rounds without re-executing completed exclusive mutations or accepting stale retry events.

**M14 exit criteria:** prompts requesting workspace changes reliably lead to appropriate tool invocation while explanation-only questions remain text-only; transient provider failures recover without duplicate output or mutations; every accepted tool call reaches an explicit result/terminal state; cancellation and stale events remain safe; retry/tool state is visible in both Agent surfaces; deterministic fake-provider/editor tests cover the complete lifecycle.

### Milestone 15: Application shell separation

**Status: complete.** The headless scenario consumer established the remaining boundaries without a wholesale migration: executable-owned infrastructure, pure save/close policy, neutral provider/session runtime, narrow existing effect adapters, and an unchanged Elm `Model` root.

**Goal:** separate remaining application-shell policy from terminal infrastructure without destabilizing the editor or introducing a generic service framework.

- [x] Extract session-selection/provider workflow policy only where a UI-neutral consumer needs it; modal state, keymaps, props, and presentation remain in TUI.
- [x] Preserve existing `FeatureEffect`/`Completion` adapters as the terminal scheduling boundary; headless scenarios drive `AgentRun`/`ToolExecutor` directly instead of relocating generic abstractions.
- [x] Extract pure save/close decisions and close-group target selection into `editor`, leaving terminal notifications, mutation, and effect execution in TUI.
- [x] Move concrete OpenAI/SeaORM selection to executable composition when the TUI library has a real consumer requiring infrastructure independence.
- [x] Preserve the intentional Elm `Model` composition root while narrowing leaf workflow interfaces; do not split or relocate `Model` as an end in itself.
- [x] Enforce dependency direction primarily through crate manifests and headless behavioral tests rather than brittle source-text scans.

**M15 review rule:** each slice must identify a real consumer and a changed ownership boundary. Moving files or adding service abstractions without either is out of scope.

### Milestone 16: Context compaction

**Status: complete.** Threshold/manual triggers, provider-neutral summarization, revision-checked application, isolated durable records, restart restoration, and both pre-prompt/post-tool UI continuations are implemented.

**Goal:** keep long coding sessions within the active model's capacity while preserving raw history, recent work, tool-call integrity, cancellation, and honest failure behavior.

#### M16.1 — Trigger and cut-point policy

**Status: complete.** Pure planning and runtime/UI integration are implemented.

- [x] Reuse measured provider usage and the injected estimator/capacity interfaces; trigger only when `context_tokens > context_window - reserve_tokens` or through an explicit `/compact` request. Never infer a missing model capacity.
- [x] Check before a new user prompt and before a post-tool continuation, but never interrupt an accepted main-thread handoff or execute a tool merely to compact. While compaction is running, keep editing responsive and reject new Agent submissions with a preserved draft; no provider run starts until compaction finishes.
- [x] Retain recent whole turns under an explicit budget. Cut at user/assistant boundaries and never separate a tool call from its result; initial scope may decline oversized split turns rather than implementing Pi's dual-summary path.
- [x] Keep trigger, cut selection, token estimation, and retained-context projection deterministic and headlessly testable.

#### M16.2 — Provider-neutral summarization

**Status: complete.** The summarization capability and session integration are implemented.

- [x] Add a narrow summarization capability using the existing provider boundary, with tools disabled, bounded serialized input/output, cancellation, and the existing structured retry policy.
- [x] Summarize only finalized history selected by the cut policy. Preserve current user intent, confirmed file changes, failures, and relevant tool evidence without inventing effects.
- [x] Support iterative summaries by supplying the previous summary when compacting again.
- [x] On summarization failure/cancellation, retain the original projection and do not retry the user prompt or replay mutations automatically. Report failure honestly in both Agent surfaces. `Ctrl-F7` cancels an in-progress compaction without starting a provider run.

#### M16.3 — Durable summary and restore

**Boundary:** use a separate consumer-sized `CompactionStore` and owned `CompactionRecord`; do not widen `SessionStore` or change existing session/message constructors. The SeaORM implementation owns its own migration/entity/module. Runtime persistence is optional and injected, while compaction-aware loading composes with—rather than changes—the existing session loader.

- [x] Add a backend-neutral compaction record containing the summary, trigger metadata, token measurements, and stable identity of the first retained message/run. Keep original messages/tool records unchanged.
- [x] Restore and project summary + retained history in the same order after restart; reject stale compaction completions through session revision/identity checks.
- [x] Show compacting/compacted/failed state and resulting context measurement without changing the raw transcript or falsely claiming deleted history.
- [x] Test threshold/no-capacity behavior, safe cut points, repeated compaction, cancellation/failure, stale completion, restart restoration, and post-tool continuation without duplicate output or mutation replay.

**M16 exit criteria:** an over-threshold session can be compacted and continued after restart with summary + recent whole-turn/tool context; raw history remains intact; failed/cancelled summarization changes no provider history; active tools and editor state remain safe. Branching, branch summaries, split-turn dual summaries, extension hooks, and provider cache management remain out of scope.

### Milestone 17: Headless agent test and debug harness

**Status: complete.** Headless host/runner, real-provider debugging, and scripted lifecycle coverage are implemented without terminal or backend coupling.

**Goal:** run real provider/tool scenarios against a disposable workspace through the same `AgentRun`, `ToolExecutor`, and editor-host boundaries, receiving explicit outcomes without Ratatui, tmux, or database inspection.

#### M17.1 — Reusable headless editor host

- [x] Implement the existing `AgentHost` and `ToolExecutionContext` ports with an owned `EditorSession` and workspace root, using neutral requests/snapshots and preserving revision, no-overwrite, cancellation, and save checks.
- [x] Move only genuinely shared editor-host behavior out of the TUI adapter; keep focus, keymaps, presentation, notifications, and terminal effects in TUI.
- [x] Return an owned diagnostic report containing run status, ordered messages/events, tool results, confirmed changes, and bounded errors. Do not expose Helix, terminal, provider credentials, or backend-specific storage types.

#### M17.2 — Scriptable scenario runner

- [x] Provide an in-repository headless runner that accepts workspace, prompt, injected provider, optional fake/scripted provider behavior, and cancellation policy, then drives provider ↔ tool continuations to an explicit terminal state.
- [x] Add a minimal executable/debug entry point for real-provider smoke tests using environment-based credentials and sanitized bounded output; do not require the interactive provider-login workflow or copy secrets into logs.
- [x] Cover fresh-workspace creation, existing-file exact/full edits, empty files, consecutive mutations, provider retry/failure, cancellation, and stale events. A failing or non-executing scenario must produce nonzero status and a clear diagnostic rather than a false success.
- [x] Keep this harness available for unit/integration tests and local debugging; do not make network smoke tests mandatory for workspace builds.

**M17 exit criteria:** a developer can reproduce an agent edit failure entirely through a headless command/test and inspect actual events and file effects without tmux or SQLite guesses. The harness reuses production execution boundaries and introduces no universal service framework, stable plugin ABI, or terminal-specific shortcuts. Its concrete consumer may justify individual M15 adapter moves, but not a wholesale shell rewrite.

### Milestone 18: Consistent chronological Agent chat

**Status: complete.** Both surfaces consume the provider-neutral timeline and one shared transcript renderer. The dialog no longer shows only the latest assistant message, and the panel no longer appends tools after all conversation messages.

**Goal:** present one continuous chronological flow in both Agent surfaces: user input, thinking, answer content, tool call/result state, retry/attempt diagnostics, compaction/run information, and errors. Dialog and panel differ only in chrome, focus, and navigation policy—not in conversation content or ordering.

**Pi reference:** Pi's interactive mode maintains one chat component list. `AssistantMessageComponent` preserves thinking/text order, `ToolExecutionComponent` is inserted immediately after its assistant tool call and receives the result inline, status entries join the flow, and `ChatViewport` keeps a scrolling transcript above a fixed input dock. Adopt those semantics without Pi's extension-renderer framework, session tree, mouse model, or JavaScript runtime.

#### M18.1 — Characterization and UI-neutral timeline semantics

- [x] Add a shared characterization scenario containing multiple runs, thinking → answer → tool pending/running/result → further answer, failed attempts/retries, tool errors/cancellation, compaction, and restored history. Assert logical entry order before changing layout.
- [x] Define a provider-neutral transcript/timeline projection with typed user, thinking, answer, tool, informational, and error entries. Keep it independent of Ratatui, terminal navigation, OpenAI, SeaORM, and provider-history compaction.
- [x] Add the smallest explicit ordering metadata needed at session event reduction. Do not infer chronology from vector position, timestamps, or current rendering order; preserve run/attempt/call identity and multiple assistant messages from failed attempts.
- [x] Specify restart behavior explicitly. Restored sessions must retain exact display order when ordering metadata is available, or use one documented deterministic legacy fallback without inventing event timing. Any persisted display-order addition must remain separate from provider history and existing record constructors; no session-tree or `SessionStore` widening merely for presentation.
- [x] Distinguish persistent Agent flow entries from transient global notifications. Tool/attempt/run/compaction information belongs in the Agent timeline; unrelated Git/login/editor notifications remain in the notification center. Do not duplicate raw messages or tool results into a second content store.

#### M18.2 — One shared transcript renderer

- [x] Replace latest-assistant and messages-plus-tools rendering with one `AgentTranscript` component and typed blocks for user, thinking, answer, tool execution, information, and errors. Delete the `render_latest_assistant`/latest-metrics path after both consumers migrate.
- [x] Render each tool immediately after its originating assistant content, with call identity/summary plus requested/running/success/error/cancelled result state and bounded output/truncation metadata. Never append a separate all-tools section at the end.
- [x] Preserve ordered thinking/answer Markdown, failed-attempt content and diagnostics, raw user text, and meaningful error styling. Keep large tool output and repeated role prefixes bounded and readable.
- [x] Represent compaction at its chronological boundary with a concise informational marker, without claiming raw history was deleted or inserting a synthetic provider message.

#### M18.3 — Dialog/panel migration and navigation parity

- [x] Migrate the panel first, preserving Normal row cursor, Insert bottom-following, prompt/completion behavior, and manual-scroll position during streaming.
- [x] Migrate the dialog to the same full transcript and metrics; no latest-assistant-only or tool-free dialog path remains. Preserve PageUp/PageDown, follow-bottom behavior, bounded/centered layout, and prompt cursor geometry.
- [x] Use one transcript measurement/render calculation for both surfaces. Their layouts may keep different chrome, but status, prompt, and footer remain a fixed dock below the scrolling flow, as in Pi's `ChatViewport`.
- [x] Keep high-priority transient state such as missing model, storage warning, compaction activity, and retry backoff in the shared status dock without hiding persistent flow errors.

#### M18.4 — Cross-surface proof and documentation

- [x] For the same scenario and width, assert the same ordered timeline entries in dialog and panel. Cover narrow/short layouts, Unicode/Markdown wrapping, tool output bounds, retries, cancellation, compaction, and restart restoration.
- [x] Verify transcript metrics, cursor reveal, page scrolling, bottom-following, prompt/completion placement, and cursor visibility in both surfaces; preserve ordinary editor operation while Agent runs.
- [x] Update `docs/agent.md`, `docs/ui-contributions.md`, `docs/layout.md`, and `docs/smoke-test.md` with the single-flow contract and a manual multi-round thinking/tool/error/compaction scenario.
- [x] Run the complete workspace tests, Clippy, formatting, and headless M17 scenarios. Provider requests, tool execution, raw history, persistence, cancellation, and editor mutations must remain behaviorally unchanged.

**M18 exit criteria:** both surfaces show the same complete chronological Agent flow with tools adjacent to their calls and thinking/answer/error content in order; no latest-assistant-only dialog or end-appended tool list remains; navigation and restoration are deterministic; and all existing provider/tool/editor tests pass.

**Non-goals:** no universal tool-renderer plugin API, session tree, mouse interaction, speculative collapsible-thinking/tool-expansion controls, or parallel dialog/panel render implementations. Evaluate those controls only after the shared flow is stable.

### Milestone 19: Agent-oriented search and dependency inspection

**Status: complete.** Search scopes, bounded dependency traversal, interface-driven adapters, and portable headless scripts are implemented and tested.

**Goal:** let the Agent find dependency/source evidence through a small explicit search contract without making every workspace search slow, noisy, or less safe. Human explorer, picker, and project-grep ignore behavior remains unchanged.

#### M19.1 — Reproduce and define search scope semantics

- [x] Turn the behavior into a self-contained fixture: application config references `partialPrefetching`/`agentFeedback`, while minimal mock `node_modules/next` documentation explains those warnings. Prove the current default misses it and the new explicit scope finds it without a real Next.js installation, network, SQLite, or credentials.
- [x] Define three distinct scopes: workspace default (current ignore policy), explicit file/directory path (targeted intent, ignored files included), and explicit `include_ignored` workspace search (opt-in broad search). Do not encode these as unrelated imperative flags.
- [x] Accept workspace-relative files **and directories** for `path`. An explicit dependency directory such as `node_modules/next` must be searchable even though the default walker ignores it. Keep canonical workspace containment, regular-text-file checks, and symlink/outside rejection.
- [x] Add an optional file glob for narrowing large directory searches. `.git` internals remain excluded in every scope, including `include_ignored`; never treat ignored-path access as access outside the workspace.

#### M19.2 — Interface-driven search composition

- [x] Keep `app::search` as the UI-neutral search core: owned `SearchQuery`, `SearchScope`, `SearchLimits`, `SearchReport`, rows, and ignored/skipped/truncation metadata. Reuse the existing compiled regex matcher; do not introduce a matcher trait without a second real implementation.
- [x] Define narrow `SearchCandidates` and `SearchTextSource` ports at the I/O boundary. The production workspace adapter owns deterministic traversal, canonical containment, ignore policy, regular-file checks, and scan budgets; an Agent adapter adds open-buffer snapshots through `ToolContext`. Do not create a universal filesystem service or make pure search formatting depend on `ToolResult`, `Model`, or Ratatui.
- [x] Map `SearchScope` to traversal policy in one place: workspace default, explicit path, and include-ignored. Agent `GrepTool` becomes a small request/result adapter, while existing human project search can consume the same default-scope core without changing its UX or ignore behavior.
- [x] Implement bounded explicit-directory and include-ignored traversal with optional glob narrowing. `.git` internals remain excluded in every scope, and canonical workspace/symlink rules do not change.
- [x] Add explicit scan-file/total-byte limits alongside existing per-file, match, context, and output bounds. Reaching any limit marks the report truncated; no-match output distinguishes ignored exclusion, unreadable entries, and truncated scans instead of hiding those outcomes.
- [x] Update only the Agent tool descriptor/prompt guidelines with scope rules and dependency examples. Do not add keyword classifiers, provider-specific branches, or automatic dependency scans on every prompt.

#### M19.3 — Headless scenario matrix and regression proof

- [x] Keep `AgentScenario` as the production-path runner, and extract a small public script API from its current test-local provider helper: ordered provider rounds, tool calls, answers, failures, and retries. Avoid a general fixture framework or another Agent engine.
- [x] Allow optional tool-registry injection for focused tool scenarios while retaining `ToolRegistry::standard` by default. Reports continue to expose run status, events, tool results, changes, and warnings without SQLite or terminal inference.
- [x] Cover self-contained JavaScript/Next.js, Python package/venv, Rust project/target, and frontend/backend monorepo fixtures. Each proves default ignore behavior, explicit file/directory dependency search, `include_ignored`, glob narrowing, and honest truncation as applicable; no real package installation is required.
- [x] Add fake candidate/text-source implementations for pure scope/report tests, plus temporary-directory integration tests for canonical paths, `.git` exclusion, binary skipping, symlink escape, and scan/output bounds.
- [x] Verify existing workspace grep, file reads, human project search, chronological tool rendering, and all provider/editor behavior remain unchanged. Run the full workspace suite, Clippy, formatting, and M17 scenarios.
- [x] Update `docs/agent-tools.md`, `docs/agent.md`, `docs/agent-debug.md`, and `docs/smoke-test.md` with the port boundaries, scope contract, public script example, and dependency-debugging recipe.

**M19 exit criteria:** pure search behavior is separated from narrow candidate/text-source ports; Agent and human adapters can compose the same default-scope core; targeted dependency evidence is searchable with honest bounds; and public headless scripts reproduce ecosystem-specific scenarios without network, credentials, SQLite, or machine-local history.

**Non-goals:** no default include-all dependency scan, arbitrary shell execution, unlimited traversal, universal filesystem/matcher abstractions, or new UI progressive-disclosure controls. The previously suggested transcript expansion work is deferred until this Agent-evidence problem is fixed.

### Milestone 20: Bounded Agent command execution

**Status: proposed check/fix.** A project may require `bun run build` or an equivalent local command to expose actual warnings and verify a fix. The current Agent can only inspect files and repeatedly tells the user it has no terminal tool. File inspection remains necessary, but it is not a substitute for running a bounded verification command.

**Goal:** execute a small local build/test command with explicit exit status, timeout, cancellation, environment, and output limits. Preserve the existing editor and tool safety model; do not add an unrestricted persistent shell.

#### M20.1 — Executor and result contract

- [ ] Define a portable mock-project regression where a package script emits the configuration warnings needed for diagnosis. Prove the current tool registry cannot execute it, then run the same script through the new executor without requiring Bun, npm, network, SQLite, or machine-local history.
- [ ] Add provider-neutral `CommandRequest`/`CommandResult` values: command, fixed workspace root, optional timeout, exit code/status, cancellation, timeout, truncation, and bounded combined stdout/stderr. Define a consumer-sized `CommandExecutor` port with a production local-process adapter and small fakes for lifecycle tests.
- [ ] Make execution policy explicit: no caller-selected working directory or interactive stdin, a finite default timeout and maximum, bounded output, and no detached/background process left running. Nonzero exits are honest tool errors with output retained, not false success or hidden failures.
- [ ] Keep the execution context composition backward-compatible where practical, but supply the active run's `CancellationToken` to the executor. Do not pretend the existing synchronous `ImmediateTool` contract is sufficient for an unbounded process wait.

#### M20.2 — Safe production execution and tool adapter

- [ ] Run process waits off the main update thread and kill the whole process group on cancellation/timeout. Cover spawn failure, early cancellation, late output, descendants, and process reaping without leaking handles or blocking the terminal.
- [ ] Use a bounded environment policy: preserve only required locale/path/runtime values, never forward provider credentials or session secrets, and do not expose secrets in results or logs.
- [ ] Register one exclusive shell/bash tool through `ToolRegistry`, with descriptor guidelines for build/test verification and output limits. Exclusive rounds prevent concurrent editor mutations; no keyword allowlist or fabricated command-success classifier is introduced.
- [ ] Preserve output as data: combined output is bounded and truncation is explicit. Distinct exit, timeout, cancellation, and spawn/IO failures produce actionable results without automatic retry or mutation replay.

#### M20.3 — Lifecycle and project verification

- [ ] Use fake executors for request/result mapping and real `/bin/sh` integration for output, nonzero exit, timeout, cancellation, process-group cleanup, and truncation. Tests must not require Bun or other language runtimes.
- [ ] Add a public headless scenario that runs a mock package build, captures its warning, then uses the evidence in the next provider round. Cover success, warning/nonzero output, and cancellation without a follow-up mutation.
- [ ] Run the complete workspace suite, Clippy, formatting, and M17 scenarios. Update `docs/agent-tools.md`, `docs/agent.md`, `docs/agent-debug.md`, and `docs/smoke-test.md`; remove shell execution from deferred-tool lists only after the bounded contract is proven.

**M20 exit criteria:** the Agent can run a bounded local build/test command and use actual output to diagnose a project, with finite execution time, honest exit status, secret-safe environment, bounded output, and proven cancellation/process cleanup.

### Milestone 21: Atomic paste and collapsed large text

**Status: proposed check/fix.** Crossterm `Event::Paste` is currently ignored, and `TextInput::insert_str` inserts one character at a time. Pasted newlines can therefore become key-driven submission, while long pastes cause excessive cursor movement and redraw work. Ctrl-V already has a useful revision-checked `PasteTarget`/clipboard effect, but it is composed only for provider-login forms.

**Goal:** paste once as an atomic text operation, keep large content readable through stable collapsed markers, preserve full text for Agent submission, and reuse the existing Ctrl-V capability without changing provider-login's single-line validation.

#### M21.1 — Atomic terminal paste

- [ ] Add `TextInputEvent::Paste(String)` and route `Event::Paste` through the active input context rather than translating pasted characters into keys. Enable bracketed paste at terminal startup and disable it on every normal/panic cleanup path.
- [ ] Normalize CRLF/CR and filter unsupported control characters without interpreting Enter, Ctrl, or escape content as commands. Newlines in pasted text must never submit an Agent prompt or activate a menu item.
- [ ] Replace per-character `insert_str` looping with direct UTF-8-safe range insertion and one `TextInputChange`. Preserve small-paste behavior for provider login, file/theme pickers, and existing edit handlers.
- [ ] Define capability policy for full `Edit` inputs versus character-only prefix parsers. Only compatible inputs accept paste; no prefix workflow is silently submitted or activated by pasted content.

#### M21.2 — Collapsed paste storage and full submission text

- [ ] Add a small paste registry with stable IDs, complete bounded source text, and markers such as `[paste #1 +12 lines]` or `[paste #1 1200 chars]`, using Pi's >10-line/>1000-character thresholds as the starting policy. Reject oversized content rather than retaining unbounded text.
- [ ] Separate display value from expanded value. The prompt renders the marker by default, while Agent submission sends the complete source text—not the marker and not a synthetic summary. Provider history and raw user messages preserve that full source.
- [ ] Treat a collapsed marker as one editing unit for cursor movement/backspace, avoiding character-by-character deletion. Provide a conflict-tested `Ctrl-O` expand/collapse action for the selected/latest paste; expansion changes presentation only and never duplicates submission content.
- [ ] Keep the existing prompt a single logical input rather than adding a multiline editor framework. Large paste remains bounded, navigable, editable, and safe in narrow layouts.

#### M21.3 — Compose Ctrl-V through the existing paste port

- [ ] Implement `PasteTarget` for Agent prompt state with explicit focus/edit revisions, then compose `capabilities::paste::PasteRequest`/`PasteCompletion` through `GeneralAction::Paste` and the existing `FormActions` capability in both Agent input contexts.
- [ ] Route terminal paste and Ctrl-V clipboard completion through the same normalization, collapse, and insertion function. Stale focus/edit completions cannot overwrite a newer draft.
- [ ] Preserve provider-login's `PasteError::Multiline` and endpoint/API-key behavior as a separate single-line policy. Do not weaken it to support Agent multiline paste.
- [ ] Cover atomic Event::Paste, Ctrl-V fallback, Unicode/CRLF/control content, small and large pastes, marker deletion/expansion, full submission text, stale revisions, and terminal cleanup in both Agent surfaces. Verify no per-character effect loop or accidental submit occurs.
- [ ] Update `docs/key-input.md`, `docs/feature-authoring.md`, `docs/agent.md`, and `docs/smoke-test.md` with paste behavior, marker semantics, Ctrl-V/Ctrl-O, and the shared capability boundary.

**M21 exit criteria:** pasted text is inserted atomically without accidental submission or slow character-wise work; large content is collapsed into bounded markers with complete expanded submission; Ctrl-V and terminal paste share one revision-checked composition path; and provider-login remains single-line.

## TBD — much later editions

- Dynamic Helix-compatible user themes and broader visual style/theming expansion. Existing built-in themes and semantic style boundaries remain unchanged.
- Third-party plugin/extension hosts. Do not add a native Rust dynamic-library ABI or unrestricted in-process third-party code; evaluate versioned, capability-based WebAssembly or out-of-process hosting only if justified by real requirements and stable internal contracts.
- DAP/debugging, completion, hover, rename, formatting, code actions, and workspace edits.
- Full Vim or Helix command compatibility, general Visual-mode operator grammar, macros, and named/register-selection workflows.
- Split views as a user-facing feature.
- Remote workspaces and non-Linux support.

## Working agreement

- Implement one reviewable milestone or vertical slice at a time; stop for review between steps.
- Keep Helix behind the editor adapter and Ratatui out of document/editing state.
- Expose exactly one cursor/selection; multi-cursor features are intentionally unsupported.
- Keep one terminal owner and one application event/update loop.
- Route file I/O, timers, and future AI work through explicit messages/effects.
- Require `cargo test --workspace`, Clippy with warnings denied, formatting, and `git diff --check` before milestone commits.
- Update `PLAN.md` and relevant design docs when behavior or priorities change.
