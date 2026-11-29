use std::ops::ControlFlow::{self, Break, Continue};

use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult};
use serde::Deserialize;

use app::{search::TextSearcher, workspace::workspace_walk};

use super::{
    ImmediateTool, ToolContext, display_path, error, parse_arguments, resolve, source_text,
    tools::success,
};

pub const MAX_GREP_MATCHES: usize = 50;

#[derive(Debug)]
pub struct GrepTool {
    descriptor: ToolDescriptor,
}

impl GrepTool {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "grep",
                "Search workspace text with a smart-case regex",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "query": {"type": "string"},
                        "path": {"type": "string", "description": "Optional workspace-relative file path"},
                        "context": {"type": "integer", "minimum": 0, "maximum": 2}
                    },
                    "required": ["query"]
                }),
            )
            .with_prompt("Search workspace text", Vec::new()),
        }
    }
}

impl Default for GrepTool {
    fn default() -> Self {
        Self::new()
    }
}

impl ImmediateTool for GrepTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn execute(&self, call: &ToolCall, context: &ToolContext) -> ToolResult {
        self.grep(call, context)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrepArguments {
    query: String,
    path: Option<String>,
    context: Option<usize>,
}

#[derive(Default)]
struct GrepOutput {
    content: String,
    matched: usize,
    truncated: bool,
}

impl GrepOutput {
    fn with_row(self, row: String) -> ControlFlow<Self, Self> {
        match self.content.len() + row.len() <= super::tools::MAX_OUTPUT {
            true => Continue(Self {
                content: self.content + row.as_str(),
                ..self
            }),
            false => Break(Self {
                truncated: true,
                ..self
            }),
        }
    }

    fn with_match(self) -> Self {
        Self {
            matched: self.matched + 1,
            ..self
        }
    }

    fn truncated(self) -> Self {
        Self {
            truncated: true,
            ..self
        }
    }

    fn or_no_matches(self) -> Self {
        match self.content.is_empty() && !self.truncated {
            true => Self {
                content: "No matches".to_string(),
                ..self
            },
            false => self,
        }
    }
}

impl GrepTool {
    fn grep(&self, call: &ToolCall, context: &ToolContext) -> ToolResult {
        self.grep_result(call, context)
            .unwrap_or_else(|result| result)
    }

    fn grep_result(
        &self,
        call: &ToolCall,
        context: &ToolContext,
    ) -> Result<ToolResult, ToolResult> {
        let arguments: GrepArguments = parse_arguments(call, "grep")?;
        (!arguments.query.is_empty())
            .then_some(())
            .ok_or_else(|| error(call, "grep requires a non-empty query".to_string()))?;
        let context_lines = arguments.context.unwrap_or(0);
        (context_lines <= 2)
            .then_some(())
            .ok_or_else(|| error(call, "grep context must be between 0 and 2".to_string()))?;
        let searcher =
            TextSearcher::new(&arguments.query).map_err(|message| error(call, message))?;
        let output = match arguments.path {
            Some(path) => self.grep_path(call, context, &searcher, &path, context_lines),
            None => self.grep_workspace(call, context, &searcher, context_lines),
        }?;
        let output = output.or_no_matches();
        Ok(success(call, output.content, output.truncated))
    }

    fn grep_path(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        searcher: &TextSearcher,
        path: &str,
        context_lines: usize,
    ) -> Result<GrepOutput, ToolResult> {
        let path = resolve(&context.root, path).map_err(|message| error(call, message))?;
        let text = source_text(&path, context).map_err(|message| error(call, message))?;
        Self::search_file(
            searcher,
            &display_path(&context.root, &path),
            &text.text,
            context_lines,
            GrepOutput::default(),
        )
        .map_err(|message| error(call, message))
    }

    fn grep_workspace(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        searcher: &TextSearcher,
        context_lines: usize,
    ) -> Result<GrepOutput, ToolResult> {
        let mut walk = workspace_walk(&context.root);
        walk.sort_by_file_path(|left, right| left.cmp(right));
        let output = walk
            .build()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.depth() > 0 && entry.file_type().is_some_and(|kind| kind.is_file())
            })
            .try_fold(GrepOutput::default(), |output, entry| {
                match output.truncated {
                    true => Break(Ok(output)),
                    false => {
                        let path = entry.path();
                        let next = match source_text(path, context) {
                            Ok(text) => Self::search_file(
                                searcher,
                                &display_path(&context.root, path),
                                &text.text,
                                context_lines,
                                output,
                            ),
                            Err(_) => Ok(output),
                        };
                        match next {
                            Ok(output) if output.truncated => Break(Ok(output)),
                            Ok(output) => Continue(output),
                            Err(message) => Break(Err(message)),
                        }
                    }
                }
            });
        match output {
            Continue(output) => Ok(output),
            Break(output) => output.map_err(|message| error(call, message)),
        }
    }

    fn search_file(
        searcher: &TextSearcher,
        display: &str,
        text: &str,
        context_lines: usize,
        output: GrepOutput,
    ) -> Result<GrepOutput, String> {
        let lines = text.lines().collect::<Vec<_>>();
        let output =
            searcher.search(text)?.into_iter().try_fold(
                output,
                |output, matched_line| match output.matched >= MAX_GREP_MATCHES {
                    true => Break(output.truncated()),
                    false => {
                        let start = matched_line.line.saturating_sub(context_lines);
                        let end = matched_line
                            .line
                            .saturating_add(context_lines + 1)
                            .min(lines.len());
                        let rows = (start..end)
                            .map(|index| format!("{display}:{}:{}\n", index + 1, lines[index]));
                        match rows
                            .into_iter()
                            .try_fold(output, |output, row| output.with_row(row))
                        {
                            Continue(output) => Continue(output.with_match()),
                            Break(output) => Break(output),
                        }
                    }
                },
            );
        Ok(match output {
            Continue(output) | Break(output) => output,
        })
    }
}
