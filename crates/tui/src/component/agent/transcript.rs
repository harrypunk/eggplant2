use eggplant_agent::{
    AgentSession, AgentTimelineEntry, CompactionSummary, ToolEvent, ToolExecutionState,
    ToolResultStatus, agent_timeline,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use super::navigation::{SurfaceNavigation, ViewportMetrics};
use crate::{agent::AgentInputMode, component::markdown::PreparedMarkdown, theme::UiTheme};

pub(super) fn render_transcript(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
    navigation: SurfaceNavigation,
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
    let entries = agent_timeline(session);
    if entries.is_empty() {
        return vec![PreparedBlock::plain(
            vec![Line::styled("No conversation yet", styles.muted)],
            styles,
        )];
    }
    entries
        .iter()
        .enumerate()
        .flat_map(|(index, entry)| {
            let spacer = index
                .checked_sub(1)
                .and_then(|previous| previous_entry(&entries, previous))
                .filter(|previous| needs_spacer(*previous, entry))
                .map(|_| PreparedBlock::spacer(styles));
            spacer
                .into_iter()
                .chain(entry_blocks(&entries, index, width, styles))
        })
        .collect()
}

fn previous_entry<'a>(
    entries: &[AgentTimelineEntry<'a>],
    index: usize,
) -> Option<AgentTimelineEntry<'a>> {
    entries.get(index).copied()
}

fn needs_spacer(previous: AgentTimelineEntry<'_>, next: &AgentTimelineEntry<'_>) -> bool {
    matches!(
        next,
        AgentTimelineEntry::User { .. }
            | AgentTimelineEntry::Tool(_)
            | AgentTimelineEntry::Compaction(_)
    ) || matches!(
        previous,
        AgentTimelineEntry::User { .. }
            | AgentTimelineEntry::Tool(_)
            | AgentTimelineEntry::Compaction(_)
            | AgentTimelineEntry::Error { .. }
    )
}

fn entry_blocks(
    entries: &[AgentTimelineEntry<'_>],
    index: usize,
    width: u16,
    styles: &UiTheme,
) -> Vec<PreparedBlock> {
    let entry = entries[index];
    let prefix = assistant_prefix(entries, index, styles);
    match entry {
        AgentTimelineEntry::User { text, .. } => {
            vec![PreparedBlock::plain(user_lines(text, styles), styles)]
        }
        AgentTimelineEntry::Thinking { text, .. } => {
            PreparedBlock::thinking(text, width, prefix, styles)
        }
        AgentTimelineEntry::Answer { text, .. } => {
            vec![PreparedBlock::answer(text, width, prefix, styles)]
        }
        AgentTimelineEntry::Error { text, .. } => {
            vec![PreparedBlock::error(text, width, prefix, styles)]
        }
        AgentTimelineEntry::Tool(event) => vec![PreparedBlock::plain(
            tool_event_lines(event, styles),
            styles,
        )],
        AgentTimelineEntry::Compaction(summary) => vec![PreparedBlock::plain(
            compaction_lines(summary, styles),
            styles,
        )],
    }
}

fn assistant_prefix(
    entries: &[AgentTimelineEntry<'_>],
    index: usize,
    styles: &UiTheme,
) -> Option<RolePrefix> {
    let starts_message = index == 0
        || matches!(entries[index - 1], AgentTimelineEntry::Error { .. })
        || !matches!(
            entries[index - 1],
            AgentTimelineEntry::Thinking { .. } | AgentTimelineEntry::Answer { .. }
        );
    starts_message.then_some(RolePrefix {
        text: "Agent: ",
        style: styles.action_hint,
    })
}

pub(super) fn conversation_metrics(
    session: &AgentSession,
    area: Rect,
    styles: &UiTheme,
) -> ViewportMetrics {
    block_metrics(&transcript_blocks(session, area.width, styles), area)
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

fn compaction_lines(summary: &CompactionSummary, styles: &UiTheme) -> Vec<Line<'static>> {
    let reason = match summary.reason {
        eggplant_agent::CompactionReason::Threshold => "threshold",
        eggplant_agent::CompactionReason::Manual => "manual",
    };
    let header = format!(
        "Context compacted · {reason} · {} → {} tokens",
        summary.tokens_before, summary.retained_tokens
    );
    let preview = tool_preview(&summary.text);
    std::iter::once(Line::styled(header, styles.muted))
        .chain((!preview.is_empty()).then(|| Line::styled(format!("  {preview}"), styles.muted)))
        .collect()
}

fn tool_event_lines(event: &ToolEvent, styles: &UiTheme) -> Vec<Line<'static>> {
    let (status, style, result) = match event.state() {
        ToolExecutionState::Requested => ("pending", styles.muted, None),
        ToolExecutionState::Running => ("running", styles.muted, None),
        ToolExecutionState::Completed(result) => {
            let (status, style) = match result.status {
                ToolResultStatus::Success => ("ok", styles.action_hint),
                ToolResultStatus::Error => ("error", styles.error),
                ToolResultStatus::Rejected => ("rejected", styles.error),
                ToolResultStatus::Cancelled => ("cancelled", styles.warning),
            };
            (status, style, Some(result))
        }
    };
    let truncated = result
        .filter(|result| result.truncated)
        .map(|_| " · truncated")
        .unwrap_or("");
    let header = Line::styled(format!("{} · {status}{truncated}", event.name), style);
    let arguments = tool_preview(&event.arguments);
    let arguments =
        (!arguments.is_empty()).then(|| Line::styled(format!("  {arguments}"), styles.muted));
    let output = result.and_then(|result| {
        let preview = tool_preview(&result.content);
        (!preview.is_empty()).then(|| Line::styled(format!("  {preview}"), styles.muted))
    });
    std::iter::once(header)
        .chain(arguments)
        .chain(output)
        .collect()
}

#[cfg(test)]
fn tool_event_line(event: &ToolEvent, styles: &UiTheme) -> Line<'static> {
    tool_event_lines(event, styles)
        .into_iter()
        .next()
        .unwrap_or_default()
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
mod timeline_tests {
    use eggplant_agent::{CompactionPlan, CompactionReason, RunId, ToolCall, ToolResult};
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::theme::Theme;

    fn render(session: &AgentSession) -> String {
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        terminal
            .draw(|frame| {
                render_transcript(
                    session,
                    frame.area(),
                    theme.ui(),
                    SurfaceNavigation::default(),
                    AgentInputMode::Insert,
                    frame.buffer_mut(),
                );
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    fn call() -> ToolCall {
        ToolCall {
            id: "read-1".to_string(),
            name: "read".to_string(),
            arguments: r#"{"path":"main.rs"}"#.to_string(),
        }
    }

    #[test]
    fn tool_call_and_result_render_between_answer_parts() {
        let mut session = AgentSession::default();
        let run = session.begin("question".to_string()).unwrap();
        session.append_delta(run, "before");
        session.record_tool_call(run, &call());
        session.complete_tool_call(
            run,
            ToolResult {
                call_id: "read-1".to_string(),
                status: ToolResultStatus::Success,
                content: "file contents".to_string(),
                truncated: false,
            },
        );
        session.append_delta(run, "after");
        session.complete(run);
        let content = render(&session);
        let before = content.find("before").unwrap();
        let tool = content.find("read · ok").unwrap();
        let arguments = content.find("main.rs").unwrap();
        let output = content.find("file contents").unwrap();
        let after = content.find("after").unwrap();

        assert!(before < tool && tool < arguments && arguments < output && output < after);
    }

    #[test]
    fn compaction_marker_appears_before_retained_conversation() {
        let mut session = AgentSession::default();
        for prompt in ["first", "second"] {
            let run = session.begin(prompt.to_string()).unwrap();
            session.append_delta(run, "answer");
            session.complete(run);
        }
        let plan = CompactionPlan {
            reason: CompactionReason::Manual,
            summarized: Vec::new(),
            retained: Vec::new(),
            first_kept_run: Some(RunId(2)),
            latest_run: Some(RunId(2)),
            tokens_before: 100,
            retained_tokens: 20,
        };
        session.apply_compaction(&plan, "earlier work".to_string());
        let content = render(&session);

        assert!(content.find("Context compacted").unwrap() < content.find("second").unwrap());
        assert!(content.contains("earlier work"));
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
                    SurfaceNavigation::default(),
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
