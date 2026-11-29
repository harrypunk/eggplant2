use eggplant_agent::{
    AgentSession, ChatMessage, MessagePart, MessageRole, ToolEvent, ToolExecutionState,
    ToolResultStatus,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use super::navigation::{PageScrollState, PanelNavigation, ViewportMetrics};
use crate::{agent::AgentInputMode, component::markdown::PreparedMarkdown, theme::UiTheme};

pub(super) fn render_transcript(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
    navigation: PanelNavigation,
    mode: AgentInputMode,
    buffer: &mut Buffer,
) -> Option<Position> {
    if area.is_empty() {
        return None;
    }
    let blocks = transcript_blocks(session, area.width, styles);
    let metrics = block_metrics(&blocks, area);
    let (offset, cursor) = navigation.viewport(metrics, mode);
    render_blocks(&blocks, area, offset, cursor, styles, buffer);
    cursor.and_then(|row| {
        (row >= offset && row < offset + usize::from(area.height)).then_some(Position::new(
            area.x,
            area.y + row.saturating_sub(offset) as u16,
        ))
    })
}

fn transcript_blocks(session: &AgentSession, width: u16, styles: &UiTheme) -> Vec<PreparedBlock> {
    let messages = message_blocks(session.messages(), width, styles);
    let tools = session
        .tool_events()
        .iter()
        .map(|event| tool_event_line(event, styles))
        .collect::<Vec<_>>();
    let tools = spaced_plain_section(tools, styles);
    messages
        .into_iter()
        .chain(tools.into_iter().flatten())
        .collect()
}

fn message_blocks(messages: &[ChatMessage], width: u16, styles: &UiTheme) -> Vec<PreparedBlock> {
    match messages {
        [] => vec![PreparedBlock::plain(
            vec![Line::styled("No conversation yet", styles.muted)],
            styles,
        )],
        messages => messages
            .iter()
            .enumerate()
            .flat_map(|(index, message)| {
                (index > 0)
                    .then(|| PreparedBlock::spacer(styles))
                    .into_iter()
                    .chain(PreparedBlock::message(
                        message,
                        width,
                        RolePrefix::for_role(message.role, styles),
                        styles,
                    ))
            })
            .collect(),
    }
}

fn spaced_plain_section(lines: Vec<Line<'static>>, styles: &UiTheme) -> Option<[PreparedBlock; 2]> {
    if lines.is_empty() {
        return None;
    }
    Some([
        PreparedBlock::spacer(styles),
        PreparedBlock::plain(lines, styles),
    ])
}

pub(super) fn render_latest_assistant(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
    scroll: PageScrollState,
    buffer: &mut Buffer,
) {
    if area.is_empty() {
        return;
    }
    let blocks = session
        .messages()
        .iter()
        .rev()
        .find(|message| message.role == MessageRole::Assistant)
        .map(|message| PreparedBlock::message(message, area.width, None, styles))
        .unwrap_or_default();
    let offset = scroll.offset(block_metrics(&blocks, area));
    render_blocks(&blocks, area, offset, None, styles, buffer);
}

pub(super) fn conversation_metrics(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
) -> ViewportMetrics {
    block_metrics(&transcript_blocks(session, area.width, styles), area)
}

pub(super) fn latest_assistant_metrics(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
) -> ViewportMetrics {
    let blocks = session
        .messages()
        .iter()
        .rev()
        .find(|message| message.role == MessageRole::Assistant)
        .map(|message| PreparedBlock::message(message, area.width, None, styles))
        .unwrap_or_default();
    block_metrics(&blocks, area)
}

#[derive(Debug)]
enum PreparedBlock {
    Plain {
        lines: Vec<Line<'static>>,
        base: Style,
    },
    Markdown {
        markdown: PreparedMarkdown,
        prefix: Option<RolePrefix>,
    },
}

#[derive(Debug, Clone)]
struct RolePrefix {
    text: &'static str,
    style: Style,
}

impl RolePrefix {
    fn for_role(role: MessageRole, styles: &UiTheme) -> Option<Self> {
        match role {
            MessageRole::User => None,
            MessageRole::Assistant => Some(Self {
                text: "Agent: ",
                style: styles.action_hint,
            }),
        }
    }

    fn width(&self) -> u16 {
        UnicodeWidthStr::width(self.text).min(usize::from(u16::MAX)) as u16
    }

    fn content_area(&self, area: Rect) -> Rect {
        let width = self.width();
        Rect {
            x: area.x.saturating_add(width),
            width: area.width.saturating_sub(width),
            ..area
        }
    }

    fn render(&self, area: Rect, buffer: &mut Buffer) {
        Paragraph::new(Line::from(Span::styled(self.text, self.style))).render(
            Rect {
                width: self.width(),
                height: 1,
                ..area
            },
            buffer,
        );
    }
}

impl PreparedBlock {
    fn message(
        message: &ChatMessage,
        width: u16,
        prefix: Option<RolePrefix>,
        styles: &UiTheme,
    ) -> Vec<Self> {
        match message.role {
            MessageRole::User => vec![Self::plain(user_lines(&message.text, styles), styles)],
            MessageRole::Assistant if message.parts().is_empty() => {
                vec![Self::answer(&message.text, width, prefix, styles)]
            }
            MessageRole::Assistant => {
                let mut prefix = prefix;
                message
                    .parts()
                    .iter()
                    .flat_map(|part| {
                        let part_prefix = prefix.take();
                        match part {
                            MessagePart::Thinking(text) => {
                                Self::thinking(text, width, part_prefix, styles)
                            }
                            MessagePart::Answer(text) => {
                                vec![Self::answer(text, width, part_prefix, styles)]
                            }
                            MessagePart::Error(text) => {
                                vec![Self::error(text, width, part_prefix, styles)]
                            }
                        }
                    })
                    .collect()
            }
        }
    }

    fn answer(text: &str, width: u16, prefix: Option<RolePrefix>, styles: &UiTheme) -> Self {
        let prefix = prefix.filter(|prefix| width > prefix.width());
        let markdown_width = prefix
            .as_ref()
            .map_or(width, |prefix| width.saturating_sub(prefix.width()));
        let fallback_prefix = prefix.as_ref().map_or("", |_| "Agent: ");
        match PreparedMarkdown::parse(text, markdown_width, styles) {
            Ok(markdown) if markdown.line_count() > 0 => Self::Markdown { markdown, prefix },
            _ => Self::plain(
                plain_message_lines(text, fallback_prefix, styles.action_hint),
                styles,
            ),
        }
    }

    fn error(text: &str, width: u16, prefix: Option<RolePrefix>, styles: &UiTheme) -> Self {
        let prefix = prefix.filter(|prefix| width > prefix.width());
        let fallback_prefix = prefix.as_ref().map_or_else(
            || "Error: ".to_string(),
            |prefix| format!("{}Error: ", prefix.text),
        );
        Self::plain(
            plain_message_lines(text, &fallback_prefix, styles.error),
            styles,
        )
    }

    fn thinking(text: &str, width: u16, prefix: Option<RolePrefix>, styles: &UiTheme) -> Vec<Self> {
        let thinking_style = styles.muted.add_modifier(Modifier::ITALIC);
        let mut header_spans = Vec::new();
        if let Some(prefix) = prefix {
            header_spans.push(Span::styled(prefix.text, prefix.style));
        }
        header_spans.push(Span::styled("▾ Thinking", thinking_style));
        let header = Self::plain(vec![Line::from(header_spans)], styles);

        let prefix = (width > 2).then_some(RolePrefix {
            text: "  ",
            style: styles.muted,
        });
        let body = match PreparedMarkdown::parse_thinking(text, width.saturating_sub(2), styles) {
            Ok(markdown) if markdown.line_count() > 0 => Self::Markdown { markdown, prefix },
            _ => Self::plain(
                text.split('\n')
                    .map(|line| Line::styled(format!("  {line}"), thinking_style))
                    .collect(),
                styles,
            ),
        };
        vec![header, body]
    }

    fn plain(lines: Vec<Line<'static>>, styles: &UiTheme) -> Self {
        Self::Plain {
            lines,
            base: styles.base,
        }
    }

    fn spacer(styles: &UiTheme) -> Self {
        Self::plain(vec![Line::default()], styles)
    }

    fn height(&self, width: u16) -> usize {
        match self {
            Self::Plain { .. } => self.paragraph().line_count(width),
            Self::Markdown { markdown, .. } => markdown.line_count(),
        }
    }

    fn render(&self, area: Rect, top_clip: usize, buffer: &mut Buffer) {
        match self {
            Self::Plain { .. } => {
                self.paragraph()
                    .scroll((top_clip.min(usize::from(u16::MAX)) as u16, 0))
                    .render(area, buffer);
            }
            Self::Markdown { markdown, prefix } => {
                let content = prefix
                    .as_ref()
                    .map_or(area, |prefix| prefix.content_area(area));
                markdown.render(content, top_clip, buffer);
                prefix
                    .as_ref()
                    .filter(|_| top_clip == 0 && area.height > 0)
                    .into_iter()
                    .for_each(|prefix| prefix.render(area, buffer));
            }
        }
    }

    fn paragraph(&self) -> Paragraph<'static> {
        let Self::Plain { lines, base } = self else {
            unreachable!("only plain blocks have paragraphs")
        };
        Paragraph::new(lines.clone())
            .wrap(Wrap { trim: false })
            .style(*base)
    }
}

fn block_metrics(blocks: &[PreparedBlock], area: Rect) -> ViewportMetrics {
    ViewportMetrics {
        content_rows: blocks.iter().map(|block| block.height(area.width)).sum(),
        viewport_rows: usize::from(area.height),
    }
}

struct PositionedBlock<'a> {
    block: &'a PreparedBlock,
    range: std::ops::Range<usize>,
}

struct VisibleBlock<'a> {
    block: &'a PreparedBlock,
    area: Rect,
    top_clip: usize,
}

impl<'a> PositionedBlock<'a> {
    fn visible(self, area: Rect, offset: usize) -> Option<VisibleBlock<'a>> {
        let viewport_end = offset.saturating_add(usize::from(area.height));
        let visible_start = self.range.start.max(offset);
        let visible_end = self.range.end.min(viewport_end);
        (visible_start < visible_end).then_some(VisibleBlock {
            block: self.block,
            area: Rect {
                y: area.y + visible_start.saturating_sub(offset) as u16,
                height: visible_end.saturating_sub(visible_start) as u16,
                ..area
            },
            top_clip: offset.saturating_sub(self.range.start),
        })
    }
}

fn positioned_blocks(
    blocks: &[PreparedBlock],
    width: u16,
) -> impl Iterator<Item = PositionedBlock<'_>> {
    blocks.iter().scan(0usize, move |start, block| {
        let block_start = *start;
        *start = start.saturating_add(block.height(width));
        Some(PositionedBlock {
            block,
            range: block_start..*start,
        })
    })
}

fn render_blocks(
    blocks: &[PreparedBlock],
    area: Rect,
    offset: usize,
    cursor: Option<usize>,
    styles: &UiTheme,
    buffer: &mut Buffer,
) {
    positioned_blocks(blocks, area.width)
        .filter_map(|block| block.visible(area, offset))
        .for_each(|visible| {
            visible.block.render(visible.area, visible.top_clip, buffer);
        });

    let viewport_end = offset.saturating_add(usize::from(area.height));
    if let Some(row) = cursor.filter(|row| *row >= offset && *row < viewport_end) {
        buffer.set_style(
            Rect {
                y: area.y + row.saturating_sub(offset) as u16,
                height: 1,
                ..area
            },
            styles.cursor_line,
        );
    }
}

fn user_lines(text: &str, styles: &UiTheme) -> Vec<Line<'static>> {
    plain_message_lines(text, "You: ", styles.muted)
}

fn plain_message_lines(text: &str, prefix: &str, prefix_style: Style) -> Vec<Line<'static>> {
    let continuation = " ".repeat(UnicodeWidthStr::width(prefix));
    text.split('\n')
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { prefix } else { &continuation };
            Line::from(vec![
                Span::styled(prefix.to_string(), prefix_style),
                Span::raw(line.to_string()),
            ])
        })
        .collect()
}

fn tool_event_line(event: &ToolEvent, styles: &UiTheme) -> Line<'static> {
    let summary = match event.state() {
        ToolExecutionState::Completed(result) => {
            let status = match result.status {
                ToolResultStatus::Success => "ok",
                ToolResultStatus::Error => "error",
                ToolResultStatus::Rejected => "rejected",
                ToolResultStatus::Cancelled => "cancelled",
            };
            let preview = tool_preview(&result.content);
            let truncated = if result.truncated {
                " · truncated"
            } else {
                ""
            };
            format!("tool {}: {status} · {preview}{truncated}", event.name)
        }
        ToolExecutionState::Requested => format!("tool {}: pending", event.name),
        ToolExecutionState::Running => format!("tool {}: running", event.name),
    };
    Line::styled(summary, styles.muted)
}

fn tool_preview(content: &str) -> String {
    content
        .lines()
        .take(2)
        .collect::<Vec<_>>()
        .join(" · ")
        .chars()
        .take(240)
        .collect()
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn visible_blocks_clip_viewport_intersections() {
        let block = PreparedBlock::Plain {
            lines: Vec::new(),
            base: Style::default(),
        };
        let area = Rect::new(10, 20, 40, 5);
        let visible = |range| {
            PositionedBlock {
                block: &block,
                range,
            }
            .visible(area, 8)
        };

        let top = visible(3..10).unwrap();
        assert_eq!(top.area, Rect::new(10, 20, 40, 2));
        assert_eq!(top.top_clip, 5);

        let bottom = visible(10..20).unwrap();
        assert_eq!(bottom.area, Rect::new(10, 22, 40, 3));
        assert_eq!(bottom.top_clip, 0);
        assert!(visible(0..3).is_none());
        assert!(visible(13..20).is_none());
    }
}

#[cfg(test)]
mod error_tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::theme::Theme;

    #[test]
    fn failed_run_renders_error_as_latest_assistant_content() {
        let mut session = AgentSession::default();
        let run = session.begin("question".to_string()).unwrap();
        session.fail(run, "tool step limit reached".to_string());
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();

        terminal
            .draw(|frame| {
                render_transcript(
                    &session,
                    frame.area(),
                    theme.ui(),
                    PanelNavigation::default(),
                    AgentInputMode::Normal,
                    frame.buffer_mut(),
                );
            })
            .unwrap();

        let content = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(content.contains("Agent: Error: tool step limit reached"));
    }
}

#[cfg(test)]
mod tool_lifecycle_tests {
    use eggplant_agent::ToolCall;

    use super::*;
    use crate::theme::Theme;

    #[test]
    fn requested_and_running_tools_have_distinct_labels() {
        let mut session = AgentSession::default();
        let run = session.begin("read".to_string()).unwrap();
        let call = ToolCall {
            id: "read-1".to_string(),
            name: "read".to_string(),
            arguments: "{}".to_string(),
        };
        session.record_tool_call(run, &call);
        let theme = Theme::default();
        let text = |line: Line<'static>| {
            line.spans
                .into_iter()
                .map(|span| span.content.into_owned())
                .collect::<String>()
        };

        assert!(text(tool_event_line(&session.tool_events()[0], theme.ui())).contains("pending"));
        session.start_tool_call(run, &call.id);
        assert!(text(tool_event_line(&session.tool_events()[0], theme.ui())).contains("running"));
    }
}
