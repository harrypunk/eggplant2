# AI agent architecture

Status: M12.1–M12.8 and M16–M17 are implemented. Multi-turn chat, OpenAI streaming, bounded tools, automatic writes, durable linear sessions, session restoration, Pi-style provider-context estimation, threshold/manual compaction, and headless production-path scenarios are complete.

The agent is a primary Eggplant workflow, not a detached chat window or an excuse to bypass editor safety. It should make a small coding task feel like a natural extension of navigation, search, diagnostics, and editing.

Detailed tool contracts live in [Agent tools](agent-tools.md). Implementation order and exit criteria live in [PLAN Milestone 12](../PLAN.md#milestone-12-inline-ai-agent).

## Product principles

1. **Inline first:** ask a question or give a task without leaving the current editing context.
2. **One session, two views:** the inline popup and tool panel render the same conversation and run state.
3. **Visible work:** streaming text, tool calls, automatic mutations, failures, and cancellation are understandable without reading logs.
4. **Small agent loop:** model response → bounded tool call → tool result → model response, with explicit stop conditions.
5. **Reuse Eggplant:** tools use existing filesystem, search, document, buffer, revision, and save boundaries.
6. **Untrusted model output:** a model can request a tool; Eggplant validates and executes it only under the registered tool contract and editor invariants.
7. **No second editor:** agent updates use the same Elm-style message/effect loop and preserve one terminal owner.

## Lessons from Pi

Study the official [Pi repository](https://github.com/earendil-works/pi); the local reference checkout is `/home/j9/work/fork/pi`. Its useful dependency direction is `pi-ai` provider streams → `pi-agent-core` loop/tools → coding-agent sessions/adapters, with `pi-tui` separate from agent behavior. The full coding-agent now includes substantial retry, compaction, caching, extension, MCP, and session-tree machinery; read the core first rather than treating the entire checkout as minimal.

Adopt these ideas:

- A provider-neutral conversation made of owned messages and streaming events.
- An agent loop independent of terminal rendering and key handling.
- Tools described by narrow request/result contracts and executed outside the model abstraction.
- Session state that can drive interactive, print, or other frontends without encoding terminal policy.
- Pi core's lack of built-in tool approval prompts: Eggplant's supported `read`/`grep`/`edit`/`write`/`create`/`bash` calls execute without per-call or session approval while retaining Eggplant's validation and editor invariants.
- Useful defaults without requiring sub-agents, plan mode, an extension host, or a general plugin platform in the first slice.

Do not copy:

- Node.js or Pi as a runtime dependency of Eggplant.
- Pi's extension/package ecosystem, RPC surface, telemetry stack, or terminal toolkit.
- Unbounded workspace access or any bypass of Eggplant's canonical-path, revision, exact-match, no-overwrite, and save checks merely because approval prompts are absent.
- A large provider SDK abstraction before one fake provider and one real streaming provider have proven the required interface.

Pi is a reference implementation to learn from, not code to transliterate. Prefer the smallest Rust interfaces that satisfy Eggplant's actual workflows.

### Pi reading map

Read these in order before designing Eggplant interfaces:

| Area | Official source | What to learn |
| --- | --- | --- |
| Agent loop | [`agent-loop.ts`](https://github.com/earendil-works/pi/blob/main/packages/agent/src/agent-loop.ts), [`types.ts`](https://github.com/earendil-works/pi/blob/main/packages/agent/src/types.ts) | Ordinary async loop, discriminated events, validated tools, errors as results. |
| Provider streams | [`ai/types.ts`](https://github.com/earendil-works/pi/blob/main/packages/ai/src/types.ts), [`event-stream.ts`](https://github.com/earendil-works/pi/blob/main/packages/ai/src/utils/event-stream.ts) | Narrow stream contract, ordered deltas, authoritative final result. |
| Stateful wrapper | [`agent.ts`](https://github.com/earendil-works/pi/blob/main/packages/agent/src/agent.ts) | Active-run ownership, cancellation, transcript mirror, queued steering. |
| Coding tools | [`tools/index.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/tools/index.ts), [`truncate.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/tools/truncate.ts) | Small backend ports, model/UI result separation, actionable truncation. |
| Sessions | [`agent-session.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/agent-session.ts), [`session-format.md`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/session-format.md) | Explicit ownership and finalized-message persistence; defer the full tree machinery. |
| UI boundary | [`interactive-mode.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/modes/interactive/interactive-mode.ts), [`tool-execution.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/modes/interactive/components/tool-execution.ts) | UI consumes session events; components do not execute tools. |
| Security limits | [`security.md`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/security.md) | Project trust is not tool confinement; Eggplant needs stronger explicit boundaries. |

The same files are available under the local checkout for deeper reading.

## User experience

### Inline agent popup

The popup is a modal input workflow owned by the shell's existing context/modal policy. Its first version contains:

- A compact conversation/run summary above the input.
- A bottom, auto-height Unicode-aware prompt using the shared text-input component; assistant messages remain above it.
- Streaming/queued/cancelling/error status, with no waiting-for-approval phase.
- Enter to submit, Escape to hide, and an explicit cancel command for the active run.

Hiding the popup does not cancel the run. Reopening restores the current session. Markdown rendering and the `/sessions` finalized-session picker are implemented. Multiline prompts and prompt history remain later enhancements.

### Agent tool panel

The existing tools panel gains an Agent view. It is non-modal and shows:

- Project-scoped conversation messages and streaming assistant text above a bottom, auto-height input. No file or buffer needs to be open; users can write freeform prompts and project-file references such as `@src/main.rs`. `Ctrl-L` focuses panel input and `Ctrl-H` returns to the editor; Enter uses the same submit workflow.
- Current run state and elapsed activity where useful.
- Tool call names, concise arguments/summaries, bounded output, and truncation.
- Automatic mutation results and validation/save failures, without a separate approval view.
- Errors and cancellation without losing the previous transcript.

The panel and popup are two presentations of one Agent workflow. Both receive surface-specific `AgentViewProps` projections from one adapter: session, prompt, slash-command and file-reference candidates, storage warning, and theme. `AgentSurface` selects the active workflow for shared submission and commands. `AgentPrompt` owns text editing and composes independent command/reference selection states; `AgentPromptView` owns the shared menu-above-input layout and cursor geometry, so presentation changes do not require parallel prompt implementations. The dialog uses shared props directly and is centered within the editor region at a bounded 88×26 size, leaving the explorer, tools, and surrounding code visible; smaller editor areas clamp the popup. Its assistant area flexes with the remaining height while the prompt retains its measured height. The panel adds only focus and `AgentInputMode`. Neither presentation owns a separate provider connection, session, command catalog, or agent loop. Only panel Normal/Insert modes, focus presentation, and layout differ. Opening the Agent panel focuses its input. Panel Normal supports `i`, `?` help, the configured leader menu, and `Ctrl-H`/`Ctrl-L` navigation; Insert accepts text (including Space), submits with Enter, and returns to Normal with `Esc` without losing panel focus. Help is a separate modal popup, closed with `?` or `Esc`, rather than content in the conversation layout. A focused panel uses a double border and an explicit mode title. Mouse or other future input sources can still request focus directly through the geometry-only focus controller.

### Markdown responses

Assistant messages render as width-aware Markdown in both the dialog and panel. User prompts remain plain text, while tool calls/results retain bounded plain-text rows. Raw session text is never rewritten by display formatting. The selected package, exact GitHub repository, similarly named crate/custom-license warning, streaming policy, and adapter boundaries are documented in [Markdown rendering](markdown.md).

### Thinking responses

Provider-exposed reasoning is carried by `AgentEvent::ThinkingDelta` and stored in ordered `MessagePart::{Thinking, Answer}` content. Adjacent same-kind deltas coalesce, answer-only `ChatMessage.text` remains unchanged for provider history, and stale reasoning is rejected with other late deltas. OpenAI-compatible SSE decoding accepts the first non-empty visible field among `reasoning_content`, `reasoning`, and `reasoning_text`, then emits answer content in order.

Both Agent surfaces render visible-by-default thinking before/between answer parts using the shared Markdown layout with muted italic semantic styling. No reasoning is synthesized when a provider emits none. Visibility controls, durable reasoning-part records, opaque provider replay signatures, and redacted reasoning are independent follow-ups; hiding or formatting reasoning must never become a generation or provider-history policy.

Failures follow Pi's assistant-error-message model: `AgentSession::fail` appends a dedicated `MessagePart::Error` after any partial answer, creating an assistant entry when no answer exists. The latest chat therefore shows `Agent: Error: ...` rather than only a footer status or an unanswered prompt. Error text never joins answer-only provider history. `RunRecord.error` remains the durable diagnostic, and restoring a failed session rebuilds the same error part without duplicating it.

`/thinking` opens the provider's `ThinkingOption` descriptors synchronously through `AgentProvider::thinking_options`; opening it does not query `/models` or another provider endpoint. Each descriptor owns a dynamic `ThinkingId` plus display metadata, so provider-specific IDs do not require core enum changes. Up/Down and Ctrl-N/Ctrl-P reuse list navigation, Enter updates the runtime selection, and Escape restores the originating Agent surface. `OpenAiProvider` composes a `ThinkingRequestPolicy`; its default `ReasoningEffortPolicy` exposes conservative options through `high` and maps selected IDs to `reasoning_effort`. No selection or a mapping without a wire value leaves the request unchanged. Other OpenAI-compatible formats can inject their own policy without changing the selector or runtime. The current selection is runtime request policy, not thinking visibility and not yet a persisted preference.

### Transcript navigation

Both surfaces render the same `agent_timeline` projection: user messages, ordered thinking/answer parts, adjacent tool call/result state, failed-attempt diagnostics, and compaction markers. The dialog no longer has a latest-assistant-only view, and the panel no longer appends a separate tool section. Tool arguments/results remain bounded, while live sequence metadata preserves text on both sides of a tool call. Restored legacy records use a deterministic per-run fallback when no cross-type timing exists.

The dialog and panel Insert support PageUp/PageDown without introducing another editing mode. Panel Normal starts its transcript cursor at the bottom, follows streaming while in that state, moves with `j`/`k`, and reveals the cursor during page or line movement. The selected visual row receives cursor-line styling and a focused panel publishes the terminal cursor at that row; Insert keeps only the prompt cursor. Re-entering Normal resets navigation to bottom. A successfully started prompt restores the active transcript to bottom so the new exchange is visible; empty, rejected, or failed-to-begin submissions preserve the current viewport.

`component/agent/navigation.rs` segregates page offsets, panel cursor state, and surface-specific view inputs. `features/agent/navigation.rs` resolves commands and dispatches typed navigation actions, while `features/agent/ui.rs` resolves shared page geometry. Component `transcript_metrics` methods use the same content/layout calculations as rendering, preventing command/render viewport drift. The existing configured `PageScroll` percentage is reused, and no view mutates model state while rendering.

### Shared usage footer

The inline dialog and tool panel reserve one bottom row for the same pure `AgentFooter`. The left side shows cumulative `↑input ↓output` tokens for the current in-memory session and the latest provider round's context occupancy; the right side shows `provider · model`. OpenAI-compatible streaming requests use `stream_options.include_usage`, and usage events are accepted only for their matching run. Multiple tool rounds accumulate independently while the latest round supplies the context sample.

Set `features.agent.context_window` to the active model's token capacity to display `NN.N%/capacity`. OpenAI-compatible `/models` responses do not standardize this value, so the footer deliberately shows `context ?` without a capacity and `?/capacity` before the first usage report. It never guesses a capacity from a model name. Context occupancy uses warning styling above 70% and error styling above 90%.

### Current keybindings

| Action | Binding |
| --- | --- |
| Open inline Agent dialog | `Ctrl-I` |
| Dismiss dialog while preserving the run | `Esc` |
| Submit prompt | `Enter` |
| Interrupt active run or compaction | `Ctrl-F7` |
| Toggle shared Agent tool panel | `Space a t` |
| Select provider model | `Space a m` |
| Select saved session | `Space a s` |
| Select thinking options | `Space a k` |
| Open provider login | `Space a i` (`Space a p` alias) |
| Open provider logout | `Space a o` |
| Focus Agent panel input | `Ctrl-L` |
| Return from Agent panel to editor | `Ctrl-H` |

The inline dialog requires an open project, not an active buffer, and always preserves the existing prompt without injecting file or line text. External and untitled buffers do not prevent chatting. The project panel likewise starts with a freeform prompt and does not require an active buffer; both surfaces accept project-file references such as `@src/main.rs`. Without an active provider, both surfaces show `No model available · /provider or Space a i to log in`. Ordinary submission preserves the draft and publishes the same guidance instead of producing a simulated response. Provider login and `/model` remain available so the user can configure a real provider.

#### Interactive file references

Typing `@` at a token boundary immediately shows only the current workspace file, already selected for quick acceptance; no project scan or filtering runs for the empty query. Without a current workspace file, the empty menu remains local and issues no I/O. The first query character starts asynchronous workspace-file completion above either prompt-active surface, and deleting back to bare `@` cancels pending work and restores the current-file-only list. The query is the text between `@` and the cursor; Up/Down and Ctrl-N/Ctrl-P navigate, Tab or Enter accepts without submitting, and Escape dismisses the menu without changing the draft. Only candidates from the latest ready filter are selectable; pending filters expose no stale rows. Enter with no acceptable candidate follows ordinary submission, including for an unmatched literal reference. Acceptance replaces only that token, preserves the suffix, adds a trailing space, and quotes paths containing whitespace or non-ASCII punctuation. The current workspace buffer is pinned first when it matches; all other entries retain fuzzy-match rank. As in Pi's interactive editor, the submitted value is literal `@path` text rather than an implicit file attachment.

`capabilities/file_search.rs` is the single workspace walker and Nucleo matcher extracted from FilePicker. `FileReferenceState` owns only token/session lifecycle, current-buffer ranking, selection, and revision invalidation; FilePicker retains its independent query cache, preview, and open-document workflow. Scan/filter requests carry owned inputs and stale revisions cannot repopulate a dismissed or newer completion session. No `fd` executable, Pi runtime, network access, or second fuzzy-search implementation is required.

Pasted content follows the same single-logical-input model. Terminal `Event::Paste` and Ctrl-V insert once, normalize line endings, and never translate newlines into submission. More than ten lines or 1000 characters produces a stable collapsed marker with the complete source retained (up to 64 KiB). Ctrl-O expands/collapses the latest marker, backspace removes it atomically, and `AgentUiState::prompt()` returns expanded source for provider submission while `AgentPromptState` renders the display marker. Clipboard completions use `PasteTarget` revisions so focus/edit changes cannot overwrite newer drafts; provider-login remains single-line.

`AgentChatDialog` and `AgentChatHelp` are modal-session contexts, not context-stack entries. `AgentChat` and `AgentChatInsert` are derived from panel focus and `AgentInputMode`. `ModalController` is authoritative for Agent, help, and provider-login overlay visibility as well as modal input ownership. Automatic mutations do not introduce an approval context or modal transition. `AgentDialogState` records only workflow lifecycle (`Closed`, `Open`, or `Suspended`) and is not a second visibility source.

### Provider-login UX shell

`Space a i` opens provider login (`Space a p` remains an alias). The workflow has separate authentication, provider, and form pages.

#### Menus and navigation

- Account providers: `openai`, `qwen.com`, and `kimi.com`. These remain placeholders.
- The API-key menu contains the compatible providers listed below and generic key-only entries.
- Up/Down and Ctrl-N/Ctrl-P navigate menus.
- Enter opens the selected submenu or provider page.
- Escape steps back through provider pages before closing the dialog. During model loading or activation it closes the dialog immediately; late completions are ignored.

#### OpenAI-compatible forms

Each compatible provider has an independent descriptor and default endpoint. Add new providers to this table rather than expanding provider lists in the shared behavior below.

| Provider ID | Default endpoint |
| --- | --- |
| `openai` | `https://api.openai.com/v1` |
| `kimi-for-coding` | `https://api.kimi.com/coding/v1` |
| `qwen-tokenplan-individual-cn` | `https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1` |

Protocol-specific notes:

- Kimi: Pi uses Anthropic Messages at `https://api.kimi.com/coding`. Eggplant deliberately uses Kimi's OpenAI-compatible `/coding/v1` API to reuse the existing provider-neutral streaming adapter rather than adding a second transport stack.
- Qwen TokenPlan Individual CN: Pi separates Individual (Singapore) from CN (Beijing). Eggplant's explicitly CN-scoped provider uses Pi's Beijing endpoint and OpenAI Completions protocol.

The shared form and workflow apply to every table row:

- Endpoints remain editable for custom compatible endpoints, and model choices always come from the authenticated catalog rather than an embedded list.
- The API-key field is masked through an injected `TextInputViewStyle`; neither field exposes the key in debug output.
- Both fields use wrappable `TextInput` views, and dialog height follows their measured content.
- Tab loops focus through Endpoint and API key. No backward-focus binding is needed.
- Ctrl-V reads through the `ClipboardReader` interface in a background effect. Focus/edit revisions discard stale clipboard completions instead of pasting into the wrong field.
- Enter asynchronously saves the endpoint and key through `ProviderCredentialStore`. Durable saves use `~/.eggplant/ai/data.sqlite` by default; an absolute `session_db` can override it.
- Providers have independent credentials, but saving does not select a provider or model or mutate the active provider configuration.

#### Catalog and model activation

- A successful compatible-provider save fetches authenticated `GET {base_url}/models` through the injected `OpenAiProviderFactory`, using the selected provider's own stored credential.
- Successful responses are also normalized and upserted under that provider ID through `ModelCatalogStore` with `checked_at` and optional validators. Cache failures warn without blocking selection.
- Explicit loading, selection, and activation pages replace boolean workflow flags.
- Only model IDs returned by the endpoint are selectable. The list uses a bounded, selection-following viewport.
- Enter persists the chosen model and then activates that provider. Activation failures leave the selection available and do not install a provider.
- Catalog failures return to the preserved endpoint/key form, so the user can retry without re-entering secrets.
- Startup restores the most recently activated OpenAI-compatible provider/model when configuration does not explicitly select `openai` or `fake`; explicit configuration takes precedence. Providers retain independent last-selected models, while the latest activation timestamp determines the single restored runtime provider.

#### `/model` selector

- `/model` loads cached catalogs for every stored OpenAI-compatible credential, then refreshes each provider independently in the background with authenticated `GET {base_url}/models` and persists fresh results under the same provider IDs.
- The view groups models into provider sections with indented model rows. Selection uses a typed `ProviderModel { provider_id, model_id }` identity rather than a model-name string, and only that one identity is activated.
- Cached sections remain navigable during `Refreshing`. Selection is preserved by full provider/model identity; a missing selection falls back to the first model without retaining its old numeric index.
- Successful refreshes merge into the grouped list while failed providers retain their cached sections with a warning. Empty results or missing compatible credentials produce an error.
- Enter activates the selected available provider/model, persists `selected_model` on that credential, and restores the latest activation on restart. Activation failures leave the selector open without changing the active provider.
- The selector shares the general modal actions: Up/Down and Ctrl-N/Ctrl-P navigate, Enter selects, and Escape closes while restoring the originating Agent surface.

#### Provider logout

- `Space a o` and `/logout` open the same provider-logout workflow. It loads only secret-free `ProviderCredentialInfo` entries from the configured credential store; an empty store closes with a notice instead of showing a blank selector.
- Up/Down and Ctrl-N/Ctrl-P use the shared `ListNavigation` capability. Enter deletes only the selected credential through `ProviderCredentialStore::delete`; Escape closes during loading or deletion, and late completions are ignored by generation checks.
- Deleting the active provider clears its runtime provider and model rather than silently activating another credential. Other stored credentials and cached model catalogs are untouched; `/model` can be used to choose the next provider explicitly.

#### Agent slash commands

A leading `/` in the inline dialog or panel Insert input opens a live-filtered command menu above the prompt. The menu derives candidates from the shared prompt state and catalog: `/provider`, `/model`, `/thinking`, `/sessions`, `/restore`, `/compact`, `/new`, and `/logout`. `prompt_command/catalog.rs` owns `PromptCommandDefinition` values pairing pure metadata with argument policy and lazy effects. Adding a command requires one registration and its feature handler, not an enum variant, name/description match, execution match, submission parser, or another `SubmissionContext` method. Prompt state and views consume only cloned metadata; submission resolves generic `PromptCommandInvocation` values with optional arguments and execution invokes the selected `CommandId` handler. Custom catalogs use the same filter/resolve/submission/execute path.

- Command state remains shared, but view composition projects candidates only to the prompt-active `AgentSurface`. When both presentations are visible, the modal dialog takes precedence; otherwise only the focused panel in Insert mode can show the menu. The inactive presentation retains the shared text without rendering a second menu.
- Opening or changing the filter selects nothing; Enter preserves incomplete or unknown slash text without executing it.
- Tab quick-fills the first match.
- Ctrl-N/Ctrl-P quick-fill and move selection with wrapping while retaining the original query's candidates.
- Enter executes an explicitly selected command or an exact typed command after trimming surrounding whitespace, matching Pi's submission behavior. Editing away a selection therefore does not prevent a complete command from running; slash text is never submitted as a provider message.
- Executing a command clears the composer and command selection before opening its follow-up UI, matching Pi's accepted-command behavior. Unselected or unknown slash text remains editable.
- The menu height follows content within the available layout. Its selection-following viewport keeps the selected row visible.
- `/model` opens the grouped model selector, `/logout` opens provider logout, and `/thinking` opens the provider-specific thinking-option selector. `/new` replaces a finalized in-memory session with a clean `SessionId` and run sequence while retaining provider/storage configuration; active work is never discarded implicitly. `/sessions` loads a bounded recent-session page for the current workspace, with Up/Down or Ctrl-N/Ctrl-P navigation, Enter to restore, and Escape to close. When another keyset cursor is available, Tab loads older sessions while preserving selection by `SessionId`; a separate `LoadingMore` page keeps current rows visible and rejects stale/duplicate activation. `/restore <session-id>` bypasses the picker and may explicitly restore a session from another workspace. Missing or multiple IDs produce `Usage: /restore <session-id>` without clearing the draft. Direct and picker restores share the same loader/runtime transition; direct requests carry a runtime revision so late completions cannot replace a newer run, `/new`, or restore request. Its pure selector has explicit Loading/Ready/Restoring pages and generation-scoped completions; stale loads cannot replace a newer session, failures leave the list available, and closing restores the originating Agent overlay. New/restored transitions dispatch `AgentUiAction::SessionChanged`, clearing the composer and resetting dialog/panel transcript navigation without changing their lifecycle or input mode.

#### Ownership and deferred work

`provider_login` owns dialog state, commands, and modal registration. Each provider owns a separate descriptor under `provider_login/providers/`; `openai_compatible_form.rs` owns the provider-neutral endpoint/key form, and `openai_compatible_work.rs` contains only the shared protocol workflow and accepts the selected provider ID dynamically. Adding another compatible provider does not modify existing provider descriptors or add a provider-specific workflow branch. `component/agent/provider_login.rs` is a pure menu, form, and placeholder view. Provider login and model selection own modal sessions rather than context-stack entries. Opening either from the inline Agent dialog suspends and later restores the `AgentChatDialog` modal session without duplicating it in the context stack; panel Insert state resumes automatically.

Account/OAuth authentication, token refresh, and providers requiring other wire protocols remain deferred. Every compatible provider in the table supports API-key login, catalog selection, activation, `/model` refresh, and restart restoration through the shared credential-store and OpenAI-compatible factory interfaces.

## Session and run state

A provider-neutral session owns ordered conversation entries:

- User message, including explicitly captured editor context.
- Assistant text and optional provider metadata.
- Tool call, execution start, and tool result, correlated by call ID and reduced through explicit requested/running/completed state; the shared transcript reads that state rather than inferring execution from rendering.
- Run status: waiting for provider, streaming, complete, failed, or cancelled. Main-thread tool handoff does not add a waiting-for-approval status.

Every run has a `RunId`. Streaming events also have a monotonically increasing sequence. Completion/event application requires the current session and matching run identity; late deltas from an old run cannot append to a new conversation.

Consecutive submissions in one running `AgentSession` retain the same `SessionId` and advance `RunId`. A new run's initial provider request contains flattened prior user/answer turns through `AgentRequest::with_prior_history`, with the current prompt kept separate and serialized after them. Completed tool calls/results are replayed before their corresponding answer as provider evidence; thinking and incomplete calls remain excluded, and tool content participates in context estimation. `AgentSession::provider_history` groups messages by `RunId`, omits turns without answer text, and retains partial answers. Tool follow-ups within the current run carry their complete user/assistant/tool history. Headless finalized-session restoration is available through the storage/runtime snapshot boundary; `/sessions` exposes it interactively. Startup restores the latest summary checkpoint together with raw retained history.

### Context compaction

`/compact` explicitly summarizes older finalized turns, and capacity-aware threshold checks run before new prompts and post-tool continuations. Missing provider capacity disables only the automatic trigger; it never causes a model-name guess. Planning reserves 16,384 tokens and retains up to 20,000 estimated tokens of recent whole turns, including tool evidence. An oversized newest turn is left intact rather than split.

Summarization uses the existing provider/retry boundary with tools disabled and bounded input/output. The terminal remains responsive, new submissions receive a busy rejection with their draft preserved, and `Ctrl-F7` cancels compaction. Successful automatic compaction resumes the captured prompt or suspended tool continuation only after checkpoint persistence succeeds. Failed pre-prompt work does not submit; failed post-tool work terminates the run without replaying mutations. During an active run, only earlier finalized turns are summarized; the current user/assistant/tool suffix remains intact through `RunProgress::rebase_history`.

Raw messages and tool events are never deleted. Provider history becomes a labeled previous-work summary plus retained whole turns, and repeated compaction supplies the previous summary for revision. `AgentActivity::Compacting` is projected to both Agent surfaces, while the footer records the resulting context projection.

### Provider context projections

`AgentSession::answered_turns` groups answered user/assistant exchanges by `RunId`. `ConversationContextPolicy` consumes a `RequestContext` containing prior turns, current prompt, optional follow-up history, optional `ContextCapacity`, optional `TokenEstimator`, and measured provider usage. It returns a `ContextProjection` containing history, `omitted_turns`, and `ContextMeasurement`. `FullContext` preserves existing behavior. `BoundedContext` selects the latest complete turns under explicit turn/byte limits and injected token capacity without truncating text, and reports omissions and `fits_capacity` separately. The default `EstimatedTokens` policy follows Pi: `ceil(chars / 4)` for message text and tool arguments, valid usage keyed by `RunId` plus trailing turns, and full estimation when usage is missing or stale. Follow-up tool history is always complete and uses full estimation to avoid double counting. Providers may override or disable the default estimator. `AgentRuntime::set_context_policy` injects the selection policy, while `AgentProvider::token_estimator` and `context_window` supply optional provider metadata. The footer shows `~estimate/capacity` and `· omit N`; provider-reported usage remains the fallback when no projection has been recorded.

Only one foreground run per session is required initially. A second submission while active is rejected or queued explicitly; it must not silently race the current run.

Use SQLite persistence for finalized messages rather than every live delta. Pi's parent/leaf session tree and branching machinery are not initial requirements; compaction uses independent linear-session checkpoints. For relational persistence and the SeaORM boundary, see [Agent persistence](agent-persistence.md).

## Editor context

Only the inline file-focused flow captures an editor context. Project-panel runs have no implicit buffer context; their workspace root remains the project identity used by tools and persistence.

The inline prompt may capture an owned, visible context snapshot:

- Workspace root.
- Active `BufferId`, canonical path, and expected document revision.
- One-based cursor line.

Do not copy the whole workspace or every open buffer into each prompt. Tools retrieve additional content on demand. Show the user what context will be sent, and provide a way to submit without active-buffer content.

Context is a point-in-time snapshot, not authority to edit. A later main-thread tool must revalidate `BufferId` and expected revision against fresh context on the main update path.

## Runtime boundaries

`commands.rs` owns the typed `AgentCommand` catalog, registration, and dispatch; `adapter.rs` is the small `Model`-aware composition adapter. `state.rs` is the interactive compatibility façade and owns the concrete editor `ToolRegistry`. `agent-editor/src/runtime.rs` owns session/provider/run/cancellation/storage state without prompt, navigation, Ratatui, Tokio, or modal dependencies; TUI `runtime.rs` only re-exports it. `ui_state.rs` reduces typed UI actions over shared prompt/context plus dialog/panel presentation data. `presentation/dialog.rs` and `presentation/panel.rs` own their respective lifecycle/mode/navigation data and reducers; input workflows dispatch actions rather than calling open/close/follow-bottom methods or receiving mutable navigation fields. Runtime `begin` returns a typed `RunStarted` outcome with no UI side effects. Interactive submission dispatches that outcome only to the active transcript reducer, which clears the shared prompt and restores that surface's bottom state; inactive presentations are untouched. The headless `AgentScenario` uses the same runtime without becoming an `AgentSurface` or acquiring scroll/cursor methods. `dialog.rs` owns inline open/close; `panel.rs` owns focus, Normal/Insert, and help.

`context.rs` captures editor/workspace inputs. `crates/agent-editor` owns UI-neutral provider rounds, retry safety, tool-context snapshots, all five bounded tools, prepared main-thread operations, and the consumer-sized `AgentToolRuntime`/`ImmediateTool` ports; it has no Ratatui, Crossterm, Tokio, or TUI message dependency. `scenario.rs` is the minimal headless development/test consumer. `AgentScenario` injects `AgentProvider`, drives `AgentRun`, routes main-thread requests through `ToolExecutor`, reuses the borrowing `EditorHost`, performs ordinary editor saves, and returns bounded owned `ScenarioReport` diagnostics. It does not expose Helix or terminal types. `app::workspace::create_target` supplies the same no-overwrite creation to both TUI and headless hosts. For real-provider debugging, see [Headless Agent debugging](agent-debug.md) for `agent-debug` quick-start instructions, output/exit semantics, cancellation, and `AgentScenario` examples.

`agent-editor/src/registry.rs` owns the standard `ToolRegistry`, validation, descriptors, and dispatch. `agent-editor/src/host.rs` defines the high-level `AgentHost` used by prepared main-thread tools; TUI `adapter.rs` implements it for `Model` without exposing Helix views/documents. TUI `run.rs` only adapts `AgentRun` to terminal `FeatureEffect` scheduling. `agent-editor/src/execution.rs` owns main-update `ToolExecutor` coordination through the consumer-sized `ToolExecutionContext` interface and returns explicit `ToolExecutionResult::{Ignored, Completed, Failed}` outcomes; failures terminate the active run rather than stalling, and a failure after mutation retains its `EditorChange`. TUI `completion.rs` only translates optional changes and continuation requests into terminal effects; `compaction.rs` owns the shared post-tool threshold gate and explicit manual/prompt/run continuation states. `agent-editor/src/storage.rs` builds finalized records from runtime state plus an optional workspace root and loads paginated transcripts without UI state. TUI `storage.rs` only maps persistence into effects, completions, and notifications. `work.rs` retains submission and interruption policy through consumer-sized `SubmissionContext` and `InterruptionContext` interfaces rather than receiving the global `Model`; only `adapter.rs` supplies concrete surface, workspace, modal, notification, host, after-edit, and persistence coordination. Unit tests use local fake contexts, while integration tests retain real-adapter coverage.

The intended ownership is:

| Module | Responsibility |
| --- | --- |
| `eggplant-agent` | Standalone provider-neutral session, run/event identity, tool request/result values, and runtime ports; no editor/terminal/filesystem dependency. |
| Agent runtime adapter | Provider streaming, bounded agent loop, cancellation, tool-call orchestration. |
| `agent-storage` | `SessionStore`, `CompactionStore`, finalized records, and provider credential/catalog persistence; see [Agent persistence](agent-persistence.md). |
| `agent-storage-seaorm` | Bundled SeaORM SQLite adapter, versioned migrations, transactions, keyset pagination, and search; no cloud drivers. |
| `features/agent` | Session/update state, commands, typed effects/completions, popup/panel coordination. |
| Agent components | Concrete popup and panel rendering from resolved props; no I/O or provider types. |
| Existing capabilities | Filesystem/search/document/buffer/save/diff behavior and their safety checks. |
| Shell runtime | One event loop, effect scheduling, modal/focus/cursor precedence. |

Provider SDK types must not appear in `Model`, components, filesystem tools, or editor code. Ratatui types must not appear in the agent runtime.

### Existing Eggplant seams

- `manager/effect.rs` provides the generic effect/completion envelope; `features/notifications.rs` shows custom async execution, and `features/code_navigation/work.rs` already forwards multiple typed events through the shared sender. Use a similarly focused streaming adapter.
- `tools/state.rs` owns only tool-panel visibility/active selection. Agent transcript/run state must remain in `AgentSession` so hiding the panel preserves it. Extend the existing tool-content dispatcher in `ui.rs`; do not register a duplicate `PanelSlot::Tools`.
- `component/text_input.rs` supplies a stateful bordered input with local value/cursor state and Unicode-scalar Left/Right movement. `component/text_layout.rs` keeps measurement, visual wrapping, cursor geometry, and viewport selection consistent. `component/auto_height.rs` owns dialog size clamps and reserved-content policy. The Agent panel uses `TextFlow::Wrapped` with the shared `AutoHeight` policy; the editor-bounded dialog measures the same wrapped input against its available content area instead of filling the main panel. Picker and grep inputs retain `TextFlow::SingleLine`. The prompt remains one logical line, not a multiline editor.
- `capabilities/document.rs` supplies safe user-visible open behavior and the lifecycle port pattern; use it for navigation rather than treating it as the agent's bounded read tool.
- `config/mod.rs` declares typed `[features.agent]` settings. `crates/eggplant/src/composition/agent.rs` is the executable composition seam for injected providers and persistence; the TUI library exposes neutral ports and does not construct provider or database implementations.

### Streaming through the existing effect model

A run emits many ordered typed events rather than one final completion. `ProviderAgentRun::execute` forwards each provider event through the existing message sender immediately; there is no provider-specific global `Message` variant, second terminal/event loop, or callback that mutates a view. `AgentRuntime::apply_event` is the presentation-independent reducer for text deltas, usage, tools, generic main-thread tool requests, immediate-tool `ContinuationReady`, and completion/failure. The TUI completion adapter routes `MainThreadToolRequested` through main-update `ToolExecutor` and handles finalized persistence; it does not open an approval modal.

`AgentSession::append_delta` appends to the matching active run and rejects stale or post-completion text. Bottom-following transcript state reveals incoming snapshots, while manual scroll/cursor inspection is not forcibly reset by each delta. Markdown is parsed from the complete immutable text snapshot on render, matching Pi's correctness model rather than maintaining an incremental token tree.

The synchronous `FeatureEffect::perform` helper intentionally buffers events for deterministic one-shot tests. The asynchronous `execute` path is the real streaming path; a controlled-provider async test proves that partial assistant text reaches the session and becomes `Streaming` before the provider is released to emit its final text and `Complete`.

Queued output and provider/tool results remain bounded, cancellation stops further work, stale events are ignored, and hiding UI never owns the worker lifetime. Coalescing high-frequency deltas is a future measurement-driven optimization and must never reorder tool-call boundaries.

## Agent loop

The first loop is intentionally small:

1. Append user input and captured context.
2. Request a streaming model response.
3. Append ordered assistant text and tool calls.
4. Validate the provider round and resolve each call through `ToolRegistry`; unknown tool IDs produce error results.
5. Execute `PreparedTool::Immediate` results within limits and emit `ContinuationReady` with an owned continuation. For a main-thread tool, validate captured context and emit generic `MainThreadToolRequested`; an `Exclusive` tool must be the sole call in its round.
6. Append a bounded tool result.
7. Continue until the provider stops, the user cancels, an error occurs, or an output limit is reached.

Provider failures become ordered session/run error data rather than destroying the loop or panicking the UI. Do not execute tool calls from a response stopped for length or whose arguments may be truncated. Use the provider stream's authoritative final response to reconcile live deltas; a mutable partial response is not an immutable event-time snapshot.

No autonomous sub-agents, background swarms, planning framework, or unrestricted shell loop is required. Output bounds and cancellation are product features, not optional hardening.

## Provider configuration

`eggplant-agent` exposes an object-safe `AgentProvider` port: an async method that accepts an owned `AgentRequest` and emits ordered `AgentEvent` values through a callback. `AgentRequest` includes a `CancellationToken`, so `Ctrl-F7` stops provider work as well as changing session status.

The optional `eggplant-agent-openai` adapter implements that port for OpenAI-compatible `chat/completions` endpoints. Configure it in `~/.eggplant/config.toml`:

```toml
[features.agent]
provider = "openai"
model = "gpt-4o-mini"
base_url = "https://api.openai.com/v1"
api_key_env = "OPENAI_API_KEY"
```

`base_url`, `model`, and `api_key_env` default to the values shown. `context_window` is optional and controls footer occupancy plus automatic threshold compaction. Omit `provider` to leave the Agent unconfigured with the no-model login hint; no simulated provider is installed. The adapter reads the key only when a run starts; it does not store it in TOML, transcripts, notifications, logs, or tool output. Request/transport/status errors are redacted and bounded.

OpenAI-compatible HTTP requests send `User-Agent: eggplant-editor/2.0.0`, derived from the workspace package version. Streaming responses use incremental UTF-8-safe SSE decoding. Deltas arrive through the same provider-neutral session, with an authoritative completion or failure. A response stopped for length fails rather than executing tool calls. The localhost test suite verifies actual HTTP request shape, streaming events, Unicode fragmentation, status errors, and API-key redaction without external network access.

Every `AgentRequest` carries provider-neutral `DEFAULT_AGENT_INSTRUCTIONS`. The OpenAI adapter serializes them once as the leading system message on initial prompts and tool continuations without storing them as user conversation. The policy treats create/fix/update requests as execution tasks, requires inspection before editing, prohibits narrating imaginary tool activity, and requires a successful mutation result before claiming a workspace change; if no mutation succeeds, the model must state that no files changed. Explanation-only questions remain direct text answers. `tool_choice` is deliberately not forced, so availability of tools does not make every question a tool call.

The adapter's fixed request envelope, messages, function calls, and tool declarations use private Serde `Serialize` types in `request.rs`. `ThinkingRequestPolicy` returns only its typed `reasoning_effort` decision rather than mutating a JSON document. Providers still consume the provider-neutral `AgentRequest` interface rather than OpenAI wire types. Arbitrary tool JSON Schemas remain `serde_json::Value`; unknown streaming payloads are decoded separately at the response boundary. Active descriptors may also contribute prompt summaries and usage guidelines, which the adapter composes into the single system message without hardcoding tool IDs.

### Unified tool declarations and execution

`crates/agent` owns provider-neutral `ToolId`, `ToolDescriptor`, and `ToolConcurrency::{Shared, Exclusive}` values. A descriptor carries its ID, description, JSON Schema `parameters`, and concurrency without depending on OpenAI or the TUI. The production composition builds one standard application `ToolRegistry` containing `ReadTool`, `GrepTool`, `ExactReplacement`, `FullFileWrite`, `FileCreation`, and `ShellTool`. Registration rejects duplicate/empty IDs and empty descriptions; round validation uses typed errors to distinguish malformed calls from exclusive-batch violations. The same registry supplies descriptors and prepares executions. Neither `run.rs` nor `tools.rs` dispatches implementations by matching tool-name strings, and an unknown ID returns a tool error result.

Malformed identities, duplicate call IDs, and oversized arguments fail before execution. An otherwise valid batch containing an exclusive mutation is recoverable: shared tools may return results, every exclusive/main-thread call receives a corrective error without executing, and all results return to the provider so it can retry within the tool contract. Exclusive batching therefore never executes the mutation or terminates the run merely because the provider combined calls.

`AgentTool::prepare` yields `PreparedTool::{Immediate, MainThread}` (or an error result). Read/grep produce immediate results. Exact replacement and file creation are `Exclusive` and prepare `MainThreadTool` values after validating the worker's captured context. The worker then emits generic `AgentEvent::MainThreadToolRequested` with the `ToolCall` plus an owned `AgentContinuation` and exits without completing the run; neither the event nor the continuation is mutation-specific.

On the main update path, `execution.rs`'s `ToolExecutor` uses `ToolExecutionContext` to verify the pending call, take its continuation, capture fresh `ToolContext`, and re-prepare the call through the same registry. It executes the resulting main-thread operation, records the tool result, applies common after-edit effects, captures fresh context for the follow-up, and offers the continuation to the post-tool compaction gate before resuming the provider. Re-preparation is intentional: current path/revision/exact-match/no-overwrite state is checked again rather than trusting a prepared worker snapshot. Existing-file writes also retain save-in-flight checks and one undoable transaction.

A prepared `MainThreadTool` receives only the high-level `AgentHost`, which hides Helix views, documents, and history. The `Model` composition in `adapter.rs` implements that host: captured-buffer replacement delegates to `EditorSession`; path-based replacement uses `WorkspaceEditor` to prefer current open buffers, open closed files, and restore the previous active buffer; creation owns `CreateTarget`/`filesystem::create`, `DocumentFactory::open`, and `EditorSession::create_file_document` details. `EditorSession` uses detached view state internally for inactive exact replacements, so agent tools do not manage views or activate another buffer. A successful edit returns `EditorChange { buffer_id, path, revision }`; `ToolExecutor` uses that outcome to invoke the adapter's common explicit-ID auto-save/language-synchronization effects.

`OpenAiConfig` accepts an injected `Vec<ToolDescriptor>` directly or through `with_tools`. Composition passes the runtime registry's descriptors to both statically configured providers and `OpenAiFactory`. The OpenAI adapter renders only those injected IDs, descriptions, and JSON Schema parameters—its default is an empty list, with no hardcoded `read`/`grep`/`edit`/`write`/`create` declarations. It still merges incremental `tool_calls` deltas by index; declaration rendering does not execute tools.

Tool execution receives owned workspace/buffer context, not `Model`. Reads of open buffers include their `BufferId`, revision, and path so a model can construct a write request without hidden editor access. Follow-up requests serialize user, assistant, and tool-role history so the model can consume results without a second conversation or UI event loop. A `[DONE]` completion closes only the current provider round; the overall run completes after the final model response. Following Pi's `runLoop`, there is no arbitrary tool-round or tool-call count: work continues while new calls arrive and stops on natural completion, provider error/abort, an explicit end decision, or user cancellation. Cumulative tool output remains capped at 100 KiB, and invalid or duplicate call IDs are rejected before execution.

Retry attempts remain bounded and cancellation-aware. `RetryScheduled` carries provider-neutral attempt/delay metadata into the shared session; both Agent surfaces show its status during backoff and clear it on the next lifecycle event. `AttemptFailed` carries typed attempt errors separately from terminal `Failed`; a failed partial/thinking message remains visible with its diagnostic, and the next attempt starts a fresh assistant message rather than appending duplicate content. Later provider history selects only the latest nonfailed answer while retaining completed tool evidence. Retry budget resets for each provider round, and cancellation still interrupts provider work/backoff. A post-write failure may retry with the recorded tool result without re-executing the mutation. Failed-attempt errors persist in the nullable `agent_messages.attempt_error` field and restore without entering answer-only provider history.

There are no approval keys, approval modal, pending approval state, or approval-only diff; `Ctrl-F7` remains ordinary active-run cancellation. Validation, cancellation, execution, and save failures stay honest. Success means the edit or creation was applied, not that persistence succeeded, and no automatic rollback or unconditional save is claimed.

## Safety summary

- Read and grep are bounded and workspace-scoped by default. Grep also supports explicit ignored dependency directories and opt-in `include_ignored` searches; `.git` internals and outside-workspace content remain excluded.
- Read/grep/edit/write/create/bash execute automatically without per-call or session approval prompts, following Pi core's lack of built-in prompts.
- `Exclusive` tools execute alone in a provider round; currently `edit`, `write`, `create`, and `bash` are exclusive.
- Writes retain explicit `BufferId`, canonical-path, expected-revision, exact-match, and save validation; creation retains no-overwrite validation. Fresh main-update preparation repeats these checks before execution.
- Active-buffer UI commands are not unattended editing APIs.
- Bounded local build/test commands run through `CommandExecutor` with finite timeouts, secret-safe environment, process-group cancellation, and bounded output; unbounded interactive/background shell work is not supported.
- No automatic LSP workspace edits or Git mutations.
- Tool results and model text are data, never implicit commands to Eggplant.
- Ordinary editing remains usable when no provider is configured or a run fails.

See [Agent tools](agent-tools.md) for registry, path, result, revision, host-boundary, and automatic execution contracts.

## Non-goals for the first implementation

- General plugin/extension hosts or third-party native tool loading.
- Sub-agents, plan mode, autonomous background agents, or multi-session orchestration.
- Conversation branching, forking, and session trees; initial versions keep strictly linear sessions.
- Unbounded interactive/background shell commands, browser automation, or credential tools.
- Full Markdown/LSP completion UI inside the prompt.
- Automatic commit, reset, branch, merge, or history mutation.
- Bypassing auto-save, dirty-buffer, UTF-8, path, or revision invariants.

## Decisions deferred to concrete spikes

- Future tuning of the implemented byte/line limits and termination policy, informed by provider behavior and terminal responsiveness.
- Crash/in-flight recovery beyond starting a clean session, and Pi-style branching/session trees.
- Provider cache policy.
- Multi-file patch and session-review UX.

Do not resolve these questions by introducing a general framework. Record the chosen behavior when a real consumer requires it.

## Testing strategy

Use scripted fake providers and fake tool calls to cover:

- Streaming order, coalescing, cancellation, and stale run events.
- Popup hide/reopen and shared popup/panel state.
- Modal precedence, narrow terminals, Unicode, and bounded transcripts.
- Provider failure without exposing secrets or losing ordinary editing.
- Tool argument/path/result validation, unknown IDs, duplicate registrations, exclusive-round rules, and output limits.
- Generic `MainThreadToolRequested` continuation identity, fresh-context re-preparation, revision/exact-match/no-overwrite conflicts, cancellation, and save failure without false success.
- OpenAI request declarations containing exactly the injected registry descriptors.
- No real provider credentials or network access in workspace tests.

Real-provider smoke tests remain manual and must not become build requirements.
