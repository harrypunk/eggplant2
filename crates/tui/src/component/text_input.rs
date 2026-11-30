use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect, Size},
    widgets::{Block, Widget},
};

use super::text_layout::{TextFlow, TextLayout};
use crate::theme::UiTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCursorMovement {
    Left,
    Right,
    LineStart,
    LineEnd,
}

/// Semantic text-editing operations, independent of physical key bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputEvent {
    Insert(char),
    Paste(String),
    TogglePaste,
    DeleteBackward,
    DeleteToLineStart,
    Cursor(TextCursorMovement),
}

/// Result of local component input. Feature effects depend only on this stable interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextInputChange {
    content_changed: bool,
    rejected: bool,
}

impl TextInputChange {
    pub fn content_changed(self) -> bool {
        self.content_changed
    }

    pub fn rejected(self) -> bool {
        self.rejected
    }

    fn cursor_moved() -> Self {
        Self {
            content_changed: false,
            rejected: false,
        }
    }

    fn text_changed() -> Self {
        Self {
            content_changed: true,
            rejected: false,
        }
    }

    fn rejected_result() -> Self {
        Self {
            content_changed: false,
            rejected: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PasteRecord {
    id: u64,
    content: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PasteRegistry {
    next_id: u64,
    records: std::collections::BTreeMap<u64, PasteRecord>,
    expanded: std::collections::BTreeSet<u64>,
}

impl PasteRegistry {
    fn register(&mut self, content: String) -> Option<PasteRecord> {
        if content.len() > MAX_PASTE_BYTES {
            return None;
        }
        self.next_id += 1;
        let record = PasteRecord {
            id: self.next_id,
            content,
        };
        self.records.insert(record.id, record.clone());
        Some(record)
    }

    fn is_expanded(&self, id: u64) -> bool {
        self.expanded.contains(&id)
    }

    fn toggle_latest(&mut self) -> bool {
        let Some(id) = self.records.keys().next_back().copied() else {
            return false;
        };
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        true
    }

    fn marker(record: &PasteRecord) -> String {
        let lines = record.content.split('\n').count();
        let characters = record.content.chars().count();
        if lines > LARGE_PASTE_LINES {
            format!("[paste #{} +{lines} lines]", record.id)
        } else {
            format!("[paste #{} {characters} chars]", record.id)
        }
    }
}

const LARGE_PASTE_LINES: usize = 10;
const LARGE_PASTE_CHARACTERS: usize = 1000;
const MAX_PASTE_BYTES: usize = 64 * 1024;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TextCursor {
    offset: usize,
}

impl TextCursor {
    fn end(value: &str) -> Self {
        Self {
            offset: value.chars().count(),
        }
    }

    fn apply(self, value: &str, movement: TextCursorMovement) -> Self {
        let offset = self.offset(value);
        let offset = match movement {
            TextCursorMovement::Left => offset.saturating_sub(1),
            TextCursorMovement::Right => (offset + 1).min(value.chars().count()),
            TextCursorMovement::LineStart => 0,
            TextCursorMovement::LineEnd => value.chars().count(),
        };
        Self { offset }
    }

    fn insert(self, value: &mut String, character: char) -> Self {
        let offset = self.offset(value);
        value.insert(self.byte_index(value), character);
        Self { offset: offset + 1 }
    }

    fn backspace(self, value: &mut String) -> Option<Self> {
        let offset = self.offset(value);
        if offset == 0 {
            return None;
        }
        let cursor = Self { offset: offset - 1 };
        value.remove(cursor.byte_index(value));
        Some(cursor)
    }

    fn delete_to_line_start(self, value: &mut String) -> Option<Self> {
        let byte = self.byte_index(value);
        if byte == 0 {
            return None;
        }
        value.drain(..byte);
        Some(Self { offset: 0 })
    }

    fn byte_index(self, value: &str) -> usize {
        value
            .char_indices()
            .nth(self.offset(value))
            .map(|(index, _)| index)
            .unwrap_or(value.len())
    }

    fn offset(self, value: &str) -> usize {
        self.offset.min(value.chars().count())
    }
}

fn normalize_paste(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

/// Stateful single-line editor owned by a popup feature.
///
/// Value, cursor movement, and text editing are local component concerns. Features
/// forward events and react only to content changes, not cursor implementation details.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TextInput {
    value: String,
    display: String,
    pastes: PasteRegistry,
    cursor: TextCursor,
}

impl TextInput {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = TextCursor::end(&value);
        Self {
            display: value.clone(),
            value,
            pastes: PasteRegistry::default(),
            cursor,
        }
    }

    #[expect(
        clippy::misnamed_getters,
        reason = "The value is the current display projection, including expanded paste content"
    )]
    pub fn value(&self) -> &str {
        &self.display
    }

    pub fn expanded_value(&self) -> String {
        self.pastes
            .records
            .values()
            .fold(self.value.clone(), |text, record| {
                text.replace(&PasteRegistry::marker(record), &record.content)
            })
    }

    pub fn set_value(&mut self, value: impl Into<String>) {
        *self = Self::new(value);
    }

    pub fn cursor_byte(&self) -> usize {
        self.cursor.byte_index(&self.value)
    }

    /// Replace a UTF-8 boundary-aligned range and place the cursor after the replacement.
    pub fn replace_range(&mut self, range: std::ops::Range<usize>, replacement: &str) -> bool {
        if range.start > range.end
            || range.end > self.value.len()
            || !self.value.is_char_boundary(range.start)
            || !self.value.is_char_boundary(range.end)
        {
            return false;
        }
        let cursor_byte = range.start + replacement.len();
        self.value.replace_range(range, replacement);
        self.cursor = TextCursor {
            offset: self.value[..cursor_byte].chars().count(),
        };
        self.collapse_all();
        true
    }

    fn refresh_display(&mut self) {
        self.display = self.value.clone();
        for record in self.pastes.records.values() {
            if self.pastes.is_expanded(record.id) {
                self.display = self
                    .display
                    .replace(&PasteRegistry::marker(record), &record.content);
            }
        }
    }

    fn collapse_all(&mut self) {
        self.pastes.expanded.clear();
        self.refresh_display();
    }

    fn paste(&mut self, text: &str) -> TextInputChange {
        let text = normalize_paste(text);
        if text.len() > MAX_PASTE_BYTES {
            return TextInputChange::rejected_result();
        }
        let lines = text.split('\n').count();
        let characters = text.chars().count();
        if lines > LARGE_PASTE_LINES || characters > LARGE_PASTE_CHARACTERS {
            let Some(record) = self.pastes.register(text) else {
                return TextInputChange::rejected_result();
            };
            self.insert_str(&PasteRegistry::marker(&record));
        } else {
            self.insert_str(&text);
        }
        TextInputChange::text_changed()
    }

    fn toggle_paste(&mut self) -> TextInputChange {
        if self.pastes.toggle_latest() {
            self.refresh_display();
            self.cursor = TextCursor::end(&self.display);
        }
        TextInputChange::cursor_moved()
    }

    fn delete_collapsed_paste(&mut self) -> bool {
        let cursor = self.cursor_byte();
        let Some(record) = self
            .pastes
            .records
            .values()
            .find(|record| {
                !self.pastes.is_expanded(record.id)
                    && self.value[..cursor].ends_with(&PasteRegistry::marker(record))
            })
            .cloned()
        else {
            return false;
        };
        let start = cursor - PasteRegistry::marker(&record).len();
        self.value.replace_range(start..cursor, "");
        self.pastes.records.remove(&record.id);
        self.cursor = TextCursor {
            offset: self.value[..start].chars().count(),
        };
        self.refresh_display();
        true
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn insert(&mut self, character: char) {
        self.cursor = self.cursor.insert(&mut self.value, character);
        self.refresh_display();
    }

    pub fn insert_str(&mut self, text: &str) {
        let cursor = self.cursor_byte();
        self.replace_range(cursor..cursor, text);
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_collapsed_paste() {
            return true;
        }
        match self.cursor.backspace(&mut self.value) {
            Some(cursor) => {
                self.cursor = cursor;
                self.refresh_display();
                true
            }
            None => false,
        }
    }

    pub fn delete_to_line_start(&mut self) -> bool {
        match self.cursor.delete_to_line_start(&mut self.value) {
            Some(cursor) => {
                self.cursor = cursor;
                self.refresh_display();
                true
            }
            None => false,
        }
    }

    pub fn handle_event(&mut self, event: TextInputEvent) -> TextInputChange {
        match event {
            TextInputEvent::Paste(text) => self.paste(&text),
            TextInputEvent::TogglePaste => self.toggle_paste(),
            TextInputEvent::Insert(character) => {
                self.insert(character);
                TextInputChange::text_changed()
            }
            TextInputEvent::Cursor(movement) => {
                self.cursor = self.cursor.apply(&self.value, movement);
                TextInputChange::cursor_moved()
            }
            TextInputEvent::DeleteBackward => match self.backspace() {
                true => TextInputChange::text_changed(),
                false => TextInputChange::cursor_moved(),
            },
            TextInputEvent::DeleteToLineStart => match self.delete_to_line_start() {
                true => TextInputChange::text_changed(),
                false => TextInputChange::cursor_moved(),
            },
        }
    }

    pub fn view<'a>(&'a self, styles: &'a UiTheme) -> TextInputView<'a> {
        self.view_with_flow(styles, TextFlow::SingleLine)
    }

    pub fn view_with_flow<'a>(&'a self, styles: &'a UiTheme, flow: TextFlow) -> TextInputView<'a> {
        TextInputView {
            value: &self.value,
            cursor: self.cursor,
            flow,
            styles,
            style: &PLAIN_TEXT_INPUT_STYLE,
        }
    }

    pub fn measure(&self, width: u16, flow: TextFlow) -> Size {
        let layout = TextLayout::new(
            &self.value,
            self.cursor.byte_index(&self.value),
            width.saturating_sub(2),
            flow,
        );
        Size::new(width, layout.preferred_height().saturating_add(2))
    }

    pub fn cursor_position(&self, area: Rect, styles: &UiTheme) -> Option<Position> {
        self.view(styles).cursor_position(area)
    }

    pub fn cursor_position_with_flow(
        &self,
        area: Rect,
        styles: &UiTheme,
        flow: TextFlow,
    ) -> Option<Position> {
        self.view_with_flow(styles, flow).cursor_position(area)
    }
}

impl std::ops::Deref for TextInput {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.value()
    }
}

/// Original value and cursor positions supplied to a view-style implementation.
#[derive(Debug, Clone, Copy)]
pub struct TextInputStyleInput<'a> {
    pub value: &'a str,
    pub cursor_byte: usize,
    pub cursor_offset: usize,
}

/// Owned text and cursor byte produced by a view style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputStyleOutput {
    pub text: String,
    pub cursor_byte: usize,
}

/// Presentation transformation independent of text editing and cursor movement.
pub trait TextInputViewStyle: std::fmt::Debug {
    fn style(&self, input: TextInputStyleInput<'_>) -> TextInputStyleOutput;
}

#[derive(Debug)]
struct PlainTextInputStyle;

static PLAIN_TEXT_INPUT_STYLE: PlainTextInputStyle = PlainTextInputStyle;

impl TextInputViewStyle for PlainTextInputStyle {
    fn style(&self, input: TextInputStyleInput<'_>) -> TextInputStyleOutput {
        TextInputStyleOutput {
            text: input.value.to_string(),
            cursor_byte: input.cursor_byte,
        }
    }
}

/// Stateless cursor-aware rendering of a [`TextInput`] component.
#[derive(Debug, Clone, Copy)]
pub struct TextInputView<'a> {
    value: &'a str,
    cursor: TextCursor,
    flow: TextFlow,
    styles: &'a UiTheme,
    style: &'a dyn TextInputViewStyle,
}

impl<'a> TextInputView<'a> {
    pub fn new(value: &'a str, styles: &'a UiTheme) -> Self {
        Self {
            value,
            cursor: TextCursor::end(value),
            flow: TextFlow::SingleLine,
            styles,
            style: &PLAIN_TEXT_INPUT_STYLE,
        }
    }

    pub fn with_style(mut self, style: &'a dyn TextInputViewStyle) -> Self {
        self.style = style;
        self
    }

    pub fn cursor_position(self, area: Rect) -> Option<Position> {
        self.layout(area)
            .cursor_position(Block::bordered().inner(area))
    }

    fn layout(self, area: Rect) -> TextLayout {
        let output = self.style.style(TextInputStyleInput {
            value: self.value,
            cursor_byte: self.cursor.byte_index(self.value),
            cursor_offset: self.cursor.offset(self.value),
        });
        TextLayout::new(
            &output.text,
            output.cursor_byte,
            Block::bordered().inner(area).width,
            self.flow,
        )
    }
}

impl Widget for TextInputView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let surface = self.styles.popup_surface();
        let border = surface.patch(self.styles.border);
        Block::bordered()
            .style(surface)
            .border_style(border)
            .render(area, buf);
        self.layout(area).render(Block::bordered().inner(area), buf);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::theme::Theme;

    #[derive(Debug)]
    struct MaskStyle;

    impl TextInputViewStyle for MaskStyle {
        fn style(&self, input: TextInputStyleInput<'_>) -> TextInputStyleOutput {
            let text = "•".repeat(input.value.chars().count());
            let cursor_byte = text
                .char_indices()
                .nth(input.cursor_offset)
                .map(|(index, _)| index)
                .unwrap_or(text.len());
            TextInputStyleOutput { text, cursor_byte }
        }
    }

    #[test]
    fn component_moves_and_edits_at_unicode_scalar_boundaries() {
        let mut input = TextInput::default();
        ['a', '界', '🙂', 'b']
            .into_iter()
            .for_each(|character| input.insert(character));
        assert!(
            !input
                .handle_event(TextInputEvent::Cursor(TextCursorMovement::Left))
                .content_changed()
        );
        assert!(
            !input
                .handle_event(TextInputEvent::Cursor(TextCursorMovement::Left))
                .content_changed()
        );
        assert!(
            input
                .handle_event(TextInputEvent::Insert('x'))
                .content_changed()
        );
        assert_eq!(input.value(), "a界x🙂b");
        assert!(input.backspace());
        assert_eq!(input.value(), "a界🙂b");
        assert_eq!(input.cursor.byte_index(input.value()), "a界".len());
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Right));
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Right));
        assert_eq!(input.cursor, TextCursor::end(input.value()));
    }

    #[test]
    fn line_navigation_and_delete_to_start_respect_unicode_boundaries() {
        let mut input = TextInput::new("a界🙂b");
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        assert!(
            input
                .handle_event(TextInputEvent::DeleteToLineStart)
                .content_changed()
        );
        assert_eq!(input.value(), "🙂b");
        assert_eq!(input.cursor.byte_index(input.value()), 0);
        assert!(
            !input
                .handle_event(TextInputEvent::DeleteToLineStart)
                .content_changed()
        );

        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::LineEnd));
        assert_eq!(input.cursor.byte_index(input.value()), input.value().len());
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::LineStart));
        assert_eq!(input.cursor.byte_index(input.value()), 0);
    }

    #[test]
    fn insert_str_pastes_at_the_current_unicode_cursor() {
        let mut input = TextInput::new("ab");
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        input.insert_str("界🙂");
        assert_eq!(input.value(), "a界🙂b");
        assert_eq!(input.cursor.byte_index(input.value()), "a界🙂".len());
    }

    #[test]
    fn replace_range_preserves_the_suffix_and_tracks_the_unicode_cursor() {
        let mut input = TextInput::new("read @m then 界");
        assert!(input.replace_range(5..7, "@main.rs "));
        assert_eq!(input.value(), "read @main.rs  then 界");
        assert_eq!(input.cursor_byte(), "read @main.rs ".len());
        let inside_character = input.value().find('界').unwrap() + 1;
        assert!(!input.replace_range(inside_character..inside_character + 1, "invalid"));
        assert!(!input.replace_range(0..input.value.len() + 1, "invalid"));
    }

    #[test]
    fn injected_mask_style_hides_the_value_and_tracks_scalar_cursor_position() {
        let theme = Theme::default();
        let area = Rect::new(0, 0, 10, 3);
        let mut input = TextInput::new("a界🙂");
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        let style = MaskStyle;
        let view = input.view(theme.ui()).with_style(&style);
        assert_eq!(view.cursor_position(area), Some(Position::new(3, 1)));

        let mut terminal = Terminal::new(TestBackend::new(10, 3)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(view, frame.area()))
            .unwrap();
        let content = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(content.contains("•••"));
        assert!(!content.contains('a'));
        assert!(!content.contains('界'));
        assert!(!content.contains('🙂'));
    }

    #[test]
    fn cursor_position_tracks_the_component_cursor_instead_of_the_value_end() {
        let theme = Theme::default();
        let area = Rect::new(0, 0, 6, 3);
        let mut input = TextInput::new("abcdef");
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        input.handle_event(TextInputEvent::Cursor(TextCursorMovement::Left));
        assert_eq!(
            input.cursor_position(area, theme.ui()),
            Some(Position::new(4, 1))
        );

        let input = TextInput::new("abc");
        assert_eq!(
            input.cursor_position(area, theme.ui()),
            Some(Position::new(4, 1))
        );
    }

    #[test]
    fn wrapped_measurement_grows_with_visual_lines() {
        let input = TextInput::new("abc");
        assert_eq!(input.measure(20, TextFlow::SingleLine), Size::new(20, 3));
        assert_eq!(input.measure(20, TextFlow::Wrapped), Size::new(20, 3));

        let input = TextInput::new("12345678901234567890");
        assert_eq!(input.measure(10, TextFlow::Wrapped), Size::new(10, 5));
    }

    #[test]
    fn delete_backward_event_reports_actual_content_changes() {
        let mut input = TextInput::new("界");
        assert!(
            input
                .handle_event(TextInputEvent::DeleteBackward)
                .content_changed()
        );
        assert_eq!(input.value(), "");
        assert!(
            !input
                .handle_event(TextInputEvent::DeleteBackward)
                .content_changed()
        );
    }

    #[test]
    fn default_view_keeps_end_of_value_cursor_behavior() {
        let theme = Theme::default();
        let area = Rect::new(0, 0, 6, 3);
        assert_eq!(
            TextInputView::new("", theme.ui()).cursor_position(area),
            Some(Position::new(1, 1))
        );
        assert_eq!(
            TextInputView::new("a界b🙂c", theme.ui()).cursor_position(area),
            Some(Position::new(4, 1))
        );
    }

    #[test]
    fn tiny_inputs_do_not_publish_an_out_of_bounds_cursor() {
        let theme = Theme::default();
        for area in [Rect::new(0, 0, 0, 0), Rect::new(0, 0, 2, 2)] {
            assert_eq!(
                TextInputView::new("query", theme.ui()).cursor_position(area),
                None
            );
        }
    }

    #[test]
    fn renders_the_tail_when_the_value_exceeds_the_visible_width() {
        let theme = Theme::default();
        let backend = TestBackend::new(6, 3);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                frame.render_widget(TextInputView::new("abcdef", theme.ui()), frame.area())
            })
            .unwrap();

        let content = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(content.contains("def"));
        assert!(!content.contains("abcdef"));
    }

    #[test]
    fn paste_is_atomic_unicode_and_normalized() {
        let mut input = TextInput::new("a");

        let change = input.handle_event(TextInputEvent::Paste("b\r\nc界".to_string()));

        assert!(change.content_changed());
        assert_eq!(input.value(), "ab\nc界");
        assert_eq!(input.cursor_byte(), input.value().len());
    }

    #[test]
    fn large_paste_collapses_expands_and_deletes_as_one_unit() {
        let source = (1..=12)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut input = TextInput::default();
        input.handle_event(TextInputEvent::Paste(source.clone()));
        assert_eq!(input.value(), "[paste #1 +12 lines]");
        assert_eq!(input.expanded_value(), source);

        input.handle_event(TextInputEvent::TogglePaste);
        assert_eq!(input.value(), source);
        input.handle_event(TextInputEvent::TogglePaste);
        assert_eq!(input.value(), "[paste #1 +12 lines]");
        assert!(input.backspace());
        assert_eq!(input.value(), "");
        assert_eq!(input.expanded_value(), "");
    }

    #[test]
    fn oversized_paste_is_rejected_without_changing_the_draft() {
        let mut input = TextInput::new("draft");
        let change = input.handle_event(TextInputEvent::Paste("x".repeat(MAX_PASTE_BYTES + 1)));

        assert!(change.rejected());
        assert!(!change.content_changed());
        assert_eq!(input.value(), "draft");
    }
}
