use eggplant_agent::RunId;

use crate::{
    capabilities::{
        clipboard::ClipboardError,
        page_scroll::{PageScroll, ScrollDirection},
        paste::{PasteError, PasteTarget},
    },
    component::{
        agent::{SurfaceNavigation, ViewportMetrics},
        text_input::{TextInput, TextInputEvent},
    },
    file_search::FileEntry,
};

use super::{
    AgentDialogState, AgentInputMode, EditorContext, PromptCommandMovement, PromptCommandState,
    presentation::{
        dialog::{DialogAction, DialogPresentationState},
        panel::{PanelAction, PanelPresentationState},
    },
    prompt::AgentPrompt,
    references,
    sessions::SessionSelectorState,
    surface::AgentSurface,
    thinking_level::ThinkingSelectorState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentUiAction {
    OpenDialog {
        context: Option<EditorContext>,
    },
    PreparePanel,
    Dialog(DialogAction),
    Panel(PanelAction),
    RunStarted {
        surface: AgentSurface,
        run_id: RunId,
    },
    SessionChanged,
    Page {
        surface: AgentSurface,
        page: PageScroll,
        direction: ScrollDirection,
        metrics: ViewportMetrics,
    },
    MoveCursor {
        direction: ScrollDirection,
        metrics: ViewportMetrics,
    },
}

/// Shared interactive data plus independently reduced dialog/panel presentations.
#[derive(Debug, Default)]
pub(crate) struct AgentUiState {
    prompt: AgentPrompt,
    paste_revision: u64,
    dialog: DialogPresentationState,
    panel: PanelPresentationState,
    thinking_selector: ThinkingSelectorState,
    session_selector: SessionSelectorState,
    context: Option<EditorContext>,
}

impl PasteTarget for AgentUiState {
    type Revision = u64;
    type Error = PasteError;

    fn begin_paste(&mut self) -> Option<Self::Revision> {
        Some(self.paste_revision)
    }

    fn complete_paste(
        &mut self,
        revision: Self::Revision,
        result: Result<String, ClipboardError>,
    ) -> Option<Result<(), Self::Error>> {
        if revision != self.paste_revision {
            return None;
        }
        let text = match result {
            Ok(text) => text,
            Err(error) => return Some(Err(PasteError::from(error))),
        };
        if text.is_empty() {
            return Some(Err(PasteError::EmptyClipboard));
        }
        let change = self.prompt.paste(text);
        if change.rejected() {
            return Some(Err(PasteError::TooLarge));
        }
        self.invalidate_paste();
        Some(Ok(()))
    }
}

impl AgentUiState {
    fn invalidate_paste(&mut self) {
        self.paste_revision = self.paste_revision.wrapping_add(1);
    }

    pub fn reduce(&mut self, action: AgentUiAction) {
        match action {
            AgentUiAction::OpenDialog { context } => {
                self.invalidate_paste();
                self.context = context;
                self.dialog.reduce(DialogAction::Open);
            }
            AgentUiAction::PreparePanel => {
                self.invalidate_paste();
                self.context = None;
                self.panel.reduce(PanelAction::Prepare);
            }
            AgentUiAction::Dialog(action) => {
                self.invalidate_paste();
                self.dialog.reduce(action);
            }
            AgentUiAction::Panel(action) => {
                self.invalidate_paste();
                self.panel.reduce(action);
            }
            AgentUiAction::RunStarted { surface, run_id } => {
                self.invalidate_paste();
                self.prompt.complete_submission();
                match surface {
                    AgentSurface::Dialog => self.dialog.reduce(DialogAction::RunStarted(run_id)),
                    AgentSurface::Panel => self.panel.reduce(PanelAction::RunStarted(run_id)),
                }
            }
            AgentUiAction::SessionChanged => {
                self.invalidate_paste();
                self.prompt.complete_submission();
                self.dialog.reduce(DialogAction::SessionChanged);
                self.panel.reduce(PanelAction::SessionChanged);
            }
            AgentUiAction::Page {
                surface,
                page,
                direction,
                metrics,
            } => match surface {
                AgentSurface::Dialog => self.dialog.reduce(DialogAction::Page {
                    page,
                    direction,
                    metrics,
                }),
                AgentSurface::Panel => self.panel.reduce(PanelAction::Page {
                    page,
                    direction,
                    metrics,
                }),
            },
            AgentUiAction::MoveCursor { direction, metrics } => self
                .panel
                .reduce(PanelAction::MoveCursor { direction, metrics }),
        }
    }

    pub fn prompt(&self) -> String {
        self.prompt.expanded_value()
    }

    pub fn prompt_state(&self) -> &TextInput {
        self.prompt.input()
    }

    pub fn set_prompt(&mut self, value: impl Into<String>) {
        self.invalidate_paste();
        self.prompt.set_value(value);
    }

    pub fn command_state(&self) -> &PromptCommandState {
        self.prompt.command_state()
    }

    pub fn quick_fill_prompt_command(&mut self, movement: PromptCommandMovement) -> bool {
        let accepted = self.prompt.quick_fill(movement);
        if accepted {
            self.invalidate_paste();
        }
        accepted
    }

    pub fn file_references(&self) -> Option<references::FileReferenceView<'_>> {
        self.prompt.reference_view()
    }

    pub fn file_references_active(&self) -> bool {
        self.prompt.references_active()
    }

    pub fn update_file_references(
        &mut self,
        root: &std::path::Path,
        current: Option<FileEntry>,
    ) -> Option<references::FileReferenceRequest> {
        self.prompt.update_references(root, current)
    }

    pub fn select_next_file_reference(&mut self) {
        self.prompt.select_next_reference();
    }

    pub fn select_previous_file_reference(&mut self) {
        self.prompt.select_previous_reference();
    }

    pub fn dismiss_file_references(&mut self) {
        self.prompt.dismiss_references();
    }

    pub fn accept_file_reference(&mut self) -> bool {
        let accepted = self.prompt.accept_reference();
        if accepted {
            self.invalidate_paste();
        }
        accepted
    }

    pub(crate) fn complete_file_reference_scan(
        &mut self,
        revision: u64,
        result: Result<Vec<FileEntry>, String>,
    ) -> Option<references::FileReferenceRequest> {
        self.prompt.complete_reference_scan(revision, result)
    }

    pub(crate) fn complete_file_reference_filter(
        &mut self,
        revision: u64,
        results: Vec<FileEntry>,
    ) {
        self.prompt.complete_reference_filter(revision, results);
    }

    pub fn panel_mode(&self) -> AgentInputMode {
        self.panel.mode()
    }

    pub fn panel_input_context(&self) -> crate::data_object::Context {
        self.panel.input_context()
    }

    pub fn navigation(&self, surface: AgentSurface) -> SurfaceNavigation {
        match surface {
            AgentSurface::Dialog => SurfaceNavigation::Dialog(self.dialog.scroll()),
            AgentSurface::Panel => SurfaceNavigation::Panel(self.panel.navigation()),
        }
    }

    pub fn help_visible(&self) -> bool {
        self.panel.help_visible()
    }

    pub fn dialog_state(&self) -> AgentDialogState {
        self.dialog.lifecycle()
    }

    pub fn thinking_selector(&self) -> &ThinkingSelectorState {
        &self.thinking_selector
    }

    pub fn thinking_selector_mut(&mut self) -> &mut ThinkingSelectorState {
        &mut self.thinking_selector
    }

    pub fn session_selector(&self) -> &SessionSelectorState {
        &self.session_selector
    }

    pub fn session_selector_mut(&mut self) -> &mut SessionSelectorState {
        &mut self.session_selector
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_open()
    }

    pub fn context(&self) -> Option<&EditorContext> {
        self.context.as_ref()
    }

    pub fn handle_input_event(&mut self, event: TextInputEvent) {
        self.invalidate_paste();
        self.prompt.edit(event);
    }

    pub fn backspace(&mut self) {
        self.invalidate_paste();
        self.prompt.backspace();
    }

    pub fn complete_prompt_command(&mut self) {
        self.invalidate_paste();
        self.prompt.complete_submission();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentRuntime;

    #[test]
    fn collapsed_paste_uses_display_for_views_and_full_text_for_submission() {
        let source = (1..=12)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut state = AgentUiState::default();
        state.handle_input_event(TextInputEvent::Paste(source.clone()));

        assert_eq!(state.prompt_state().value(), "[paste #1 +12 lines]");
        assert_eq!(state.prompt(), source);
    }

    #[test]
    fn run_started_reduces_only_the_active_transcript() {
        let metrics = ViewportMetrics {
            content_rows: 100,
            viewport_rows: 20,
        };
        let mut state = AgentUiState::default();
        state.set_prompt("next");
        state.reduce(AgentUiAction::Page {
            surface: AgentSurface::Panel,
            page: PageScroll::default(),
            direction: ScrollDirection::Up,
            metrics,
        });
        let panel_before = state.navigation(AgentSurface::Panel);
        let run_id = AgentRuntime::default()
            .begin("next".to_string(), None, 123)
            .unwrap()
            .id;

        state.reduce(AgentUiAction::RunStarted {
            surface: AgentSurface::Dialog,
            run_id,
        });

        assert_eq!(state.prompt(), "");
        assert_eq!(state.navigation(AgentSurface::Panel), panel_before);
    }

    #[test]
    fn session_changed_clears_prompt_and_resets_both_transcript_views() {
        let metrics = ViewportMetrics {
            content_rows: 100,
            viewport_rows: 20,
        };
        let mut state = AgentUiState::default();
        state.set_prompt("draft");
        for surface in [AgentSurface::Dialog, AgentSurface::Panel] {
            state.reduce(AgentUiAction::Page {
                surface,
                page: PageScroll::default(),
                direction: ScrollDirection::Up,
                metrics,
            });
        }
        let expected = AgentUiState::default();

        state.reduce(AgentUiAction::SessionChanged);

        assert_eq!(state.prompt(), "");
        assert_eq!(
            state.navigation(AgentSurface::Dialog),
            expected.navigation(AgentSurface::Dialog)
        );
        assert_eq!(
            state.navigation(AgentSurface::Panel),
            expected.navigation(AgentSurface::Panel)
        );
    }
}
