use std::{borrow::Cow, path::PathBuf};

use app::search::{
    SearchLimits, SearchQuery, SearchScope, SearchTextSource, SearchTruncation, search,
};
use app::workspace::WorkspaceSearchCandidates;
use eggplant_agent::{ToolCall, ToolDescriptor, ToolResult};
use serde::Deserialize;

use super::{
    ImmediateTool, ToolContext, error, parse_arguments,
    tools::{MAX_FILE_BYTES, MAX_OUTPUT, success},
};

pub const MAX_GREP_MATCHES: usize = 50;
pub const MAX_GREP_SCAN_FILES: usize = 1_000;
pub const MAX_GREP_SCAN_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct GrepTool {
    descriptor: ToolDescriptor,
}

impl GrepTool {
    pub fn new() -> Self {
        Self {
            descriptor: ToolDescriptor::new(
                "grep",
                "Search workspace text with scoped, bounded smart-case regex",
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "query": {"type": "string"},
                        "path": {
                            "type": "string",
                            "description": "Optional workspace-relative file or directory; explicit paths include ignored files"
                        },
                        "glob": {
                            "type": "string",
                            "description": "Optional glob such as **/*.rs to narrow searched files"
                        },
                        "include_ignored": {
                            "type": "boolean",
                            "description": "Search ignored files workspace-wide; .git internals remain excluded"
                        },
                        "context": {"type": "integer", "minimum": 0, "maximum": 2}
                    },
                    "required": ["query"]
                }),
            )
            .with_prompt(
                "Search workspace text",
                vec![
                    "Workspace search respects ignore rules by default. For dependency evidence, set path to a package directory such as node_modules/next and optionally narrow with glob; explicit paths include ignored files. Use include_ignored only for a deliberate broad search."
                        .to_string(),
                ],
            ),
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
        self.grep_result(call, context)
            .unwrap_or_else(|result| result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrepArguments {
    query: String,
    path: Option<String>,
    glob: Option<String>,
    include_ignored: Option<bool>,
    context: Option<usize>,
}

struct AgentTextSource<'a> {
    context: &'a ToolContext,
}

impl SearchTextSource for AgentTextSource<'_> {
    fn text<'a>(
        &'a mut self,
        path: &app::search::SearchCandidate,
        max_bytes: u64,
    ) -> Result<Cow<'a, str>, String> {
        super::source_text_with_limit(&path.path, self.context, max_bytes).map(|source| source.text)
    }
}

impl GrepTool {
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
        let scope = match (arguments.path, arguments.include_ignored.unwrap_or(false)) {
            (Some(path), _) => SearchScope::ExplicitPath(PathBuf::from(path)),
            (None, true) => SearchScope::IncludeIgnored,
            (None, false) => SearchScope::Workspace,
        };
        let query = SearchQuery {
            query: arguments.query,
            scope,
            glob: arguments.glob,
            context_lines,
        };
        let limits = SearchLimits {
            max_scan_files: MAX_GREP_SCAN_FILES,
            max_scan_bytes: MAX_GREP_SCAN_BYTES,
            max_file_bytes: MAX_FILE_BYTES,
            max_matches: MAX_GREP_MATCHES,
            max_output_bytes: MAX_OUTPUT,
        };
        let mut candidates = WorkspaceSearchCandidates::new(context.root.clone());
        let mut source = AgentTextSource { context };
        let report = search(&query, &mut candidates, &mut source, limits)
            .map_err(|message| error(call, message))?;
        let truncated = !report.truncated.is_empty();
        let content = report_content(report);
        Ok(success(call, content, truncated))
    }
}

fn report_content(report: app::search::SearchReport) -> String {
    let mut content = match (report.is_empty(), report.ignored_excluded) {
        (true, true) => {
            "No matches · ignored paths excluded; use path or include_ignored for dependency search"
                .to_string()
        }
        (true, false) => "No matches".to_string(),
        (false, _) => report.content(),
    };
    let notes = report_notes(&report);
    if !notes.is_empty() {
        content.push_str(&format!("\n[{}]", notes.join(" · ")));
    }
    content
}

fn report_notes(report: &app::search::SearchReport) -> Vec<String> {
    let skipped =
        (report.skipped_files > 0).then(|| format!("{} files skipped", report.skipped_files));
    let ignored = (report.ignored_excluded && !report.is_empty())
        .then(|| "ignored paths excluded".to_string());
    let truncation = report
        .truncated
        .iter()
        .map(|reason| match reason {
            SearchTruncation::Files => "file scan limit reached",
            SearchTruncation::Bytes => "byte scan limit reached",
            SearchTruncation::Matches => "match limit reached",
            SearchTruncation::Output => "output limit reached",
        })
        .map(str::to_string);
    skipped
        .into_iter()
        .chain(ignored)
        .chain(truncation)
        .collect()
}

#[cfg(test)]
mod tests;
