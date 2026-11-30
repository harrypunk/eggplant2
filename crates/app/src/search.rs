use std::{
    borrow::Cow,
    collections::BTreeSet,
    ops::{ControlFlow, Range},
    path::PathBuf,
};

use grep_matcher::Matcher;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{SearcherBuilder, sinks::UTF8};

const MAX_RESULTS: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchLine {
    /// Zero-based document line.
    pub line: usize,
    pub text: String,
    /// UTF-8 byte ranges of every non-overlapping match on this line.
    pub match_ranges: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCandidate {
    pub path: PathBuf,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCandidateSet {
    pub entries: Vec<SearchCandidate>,
    pub ignored_excluded: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchScope {
    Workspace,
    ExplicitPath(PathBuf),
    IncludeIgnored,
}

impl SearchScope {
    pub fn is_explicit_path(&self) -> bool {
        matches!(self, Self::ExplicitPath(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub query: String,
    pub scope: SearchScope,
    pub glob: Option<String>,
    pub context_lines: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchLimits {
    pub max_scan_files: usize,
    pub max_scan_bytes: u64,
    pub max_file_bytes: u64,
    pub max_matches: usize,
    pub max_output_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SearchTruncation {
    Files,
    Bytes,
    Matches,
    Output,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRow {
    pub display: String,
    pub line: usize,
    pub text: String,
}

impl SearchRow {
    pub fn render(&self) -> String {
        format!("{}:{}:{}\n", self.display, self.line, self.text)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchReport {
    pub rows: Vec<SearchRow>,
    pub matched: usize,
    pub scanned_files: usize,
    pub scanned_bytes: u64,
    pub output_bytes: usize,
    pub skipped_files: usize,
    pub ignored_excluded: bool,
    pub truncated: BTreeSet<SearchTruncation>,
}

impl SearchReport {
    pub fn content(&self) -> String {
        self.rows.iter().map(SearchRow::render).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn should_stop(&self) -> bool {
        [
            SearchTruncation::Bytes,
            SearchTruncation::Matches,
            SearchTruncation::Output,
        ]
        .into_iter()
        .any(|reason| self.truncated.contains(&reason))
    }

    fn truncate(mut self, reason: SearchTruncation) -> Self {
        self.truncated.insert(reason);
        self
    }

    fn skip(mut self) -> Self {
        self.skipped_files += 1;
        self
    }

    fn scan(self, bytes: u64, limits: SearchLimits) -> ControlFlow<Self, Self> {
        if self.scanned_files >= limits.max_scan_files
            || self.scanned_bytes.saturating_add(bytes) > limits.max_scan_bytes
        {
            ControlFlow::Break(self.truncate(SearchTruncation::Bytes))
        } else {
            ControlFlow::Continue(Self {
                scanned_files: self.scanned_files + 1,
                scanned_bytes: self.scanned_bytes + bytes,
                ..self
            })
        }
    }

    fn with_match(mut self) -> Self {
        self.matched += 1;
        self
    }

    fn with_row(self, row: SearchRow, limits: SearchLimits) -> ControlFlow<Self, Self> {
        let bytes = row.render().len();
        if self.output_bytes.saturating_add(bytes) > limits.max_output_bytes {
            ControlFlow::Break(self.truncate(SearchTruncation::Output))
        } else {
            ControlFlow::Continue(Self {
                rows: self.rows.into_iter().chain([row]).collect(),
                output_bytes: self.output_bytes + bytes,
                ..self
            })
        }
    }
}

pub trait SearchCandidates {
    fn candidates(
        &mut self,
        query: &SearchQuery,
        limits: SearchLimits,
    ) -> Result<SearchCandidateSet, String>;
}

pub trait SearchTextSource {
    fn text<'a>(
        &'a mut self,
        path: &SearchCandidate,
        max_bytes: u64,
    ) -> Result<Cow<'a, str>, String>;
}

pub struct TextSearcher {
    matcher: grep_regex::RegexMatcher,
}

impl TextSearcher {
    pub fn new(query: &str) -> Result<Self, String> {
        let matcher = RegexMatcherBuilder::new()
            .case_smart(true)
            .build(query)
            .map_err(|error| error.to_string())?;
        Ok(Self { matcher })
    }

    /// Search one UTF-8 text snapshot with this compiled smart-case regex.
    pub fn search(&self, text: &str) -> Result<Vec<MatchLine>, String> {
        let mut matches = Vec::new();
        SearcherBuilder::new()
            .line_number(true)
            .build()
            .search_slice(
                &self.matcher,
                text.as_bytes(),
                UTF8(|line_number, line| {
                    let line_number =
                        usize::try_from(line_number.saturating_sub(1)).unwrap_or(usize::MAX);
                    let text = line.trim_end_matches(['\r', '\n']);
                    let mut match_ranges = Vec::new();
                    self.matcher
                        .find_iter(text.as_bytes(), |matched| {
                            match_ranges.push(matched.start()..matched.end());
                            true
                        })
                        .map_err(std::io::Error::other)?;
                    matches.push(MatchLine {
                        line: line_number,
                        text: text.to_string(),
                        match_ranges,
                    });
                    Ok(matches.len() < MAX_RESULTS)
                }),
            )
            .map_err(|error| error.to_string())?;
        Ok(matches)
    }
}

/// Compile a query once and search one UTF-8 text snapshot.
pub fn search_text(text: &str, query: &str) -> Result<Vec<MatchLine>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    TextSearcher::new(query)?.search(text)
}

/// Execute one scoped search through consumer-provided candidate and text-source ports.
pub fn search(
    query: &SearchQuery,
    candidates: &mut dyn SearchCandidates,
    source: &mut dyn SearchTextSource,
    limits: SearchLimits,
) -> Result<SearchReport, String> {
    if query.query.is_empty() {
        return Err("search requires a non-empty query".to_string());
    }
    let searcher = TextSearcher::new(&query.query)?;
    let candidates = candidates.candidates(query, limits)?;
    let report = SearchReport {
        ignored_excluded: candidates.ignored_excluded,
        truncated: if candidates.truncated {
            BTreeSet::from([SearchTruncation::Files])
        } else {
            BTreeSet::default()
        },
        ..SearchReport::default()
    };
    let report = candidates
        .entries
        .into_iter()
        .try_fold(report, |report, candidate| match report.should_stop() {
            true => ControlFlow::Break(Ok(report)),
            false => match source.text(&candidate, limits.max_file_bytes) {
                Err(error) if query.scope.is_explicit_path() => ControlFlow::Break(Err(error)),
                Err(_) => ControlFlow::Continue(report.skip()),
                Ok(text) => match report.scan(text.len() as u64, limits) {
                    ControlFlow::Continue(report) => {
                        search_candidate(&searcher, candidate, &text, query, limits, report)
                    }
                    ControlFlow::Break(report) => ControlFlow::Break(Ok(report)),
                },
            },
        });
    match report {
        ControlFlow::Continue(report) | ControlFlow::Break(Ok(report)) => Ok(report),
        ControlFlow::Break(Err(error)) => Err(error),
    }
}

fn search_candidate(
    searcher: &TextSearcher,
    candidate: SearchCandidate,
    text: &str,
    query: &SearchQuery,
    limits: SearchLimits,
    report: SearchReport,
) -> ControlFlow<Result<SearchReport, String>, SearchReport> {
    let lines = text.lines().collect::<Vec<_>>();
    let matches = match searcher.search(text) {
        Ok(matches) => matches,
        Err(error) => return ControlFlow::Break(Err(error)),
    };
    let report = matches.into_iter().try_fold(report, |report, matched| {
        if report.matched >= limits.max_matches {
            return ControlFlow::Break(report.truncate(SearchTruncation::Matches));
        }
        let start = matched.line.saturating_sub(query.context_lines);
        let end = matched
            .line
            .saturating_add(query.context_lines + 1)
            .min(lines.len());
        let rows = (start..end).map(|index| SearchRow {
            display: candidate.display.clone(),
            line: index + 1,
            text: lines[index].to_string(),
        });
        match rows
            .into_iter()
            .try_fold(report, |report, row| report.with_row(row, limits))
        {
            ControlFlow::Continue(report) => ControlFlow::Continue(report.with_match()),
            ControlFlow::Break(report) => ControlFlow::Break(report),
        }
    });
    match report {
        ControlFlow::Continue(report) => ControlFlow::Continue(report),
        ControlFlow::Break(report) => ControlFlow::Break(Ok(report)),
    }
}

#[cfg(test)]
mod scoped_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_lines_with_smart_case_and_unicode_text() {
        let matches = search_text("hello\nHELLO\nyellow\néclair", "ell").unwrap();
        assert_eq!(
            matches,
            vec![
                MatchLine {
                    line: 0,
                    text: "hello".to_string(),
                    match_ranges: vec![std::ops::Range { start: 1, end: 4 }],
                },
                MatchLine {
                    line: 1,
                    text: "HELLO".to_string(),
                    match_ranges: vec![std::ops::Range { start: 1, end: 4 }],
                },
                MatchLine {
                    line: 2,
                    text: "yellow".to_string(),
                    match_ranges: vec![std::ops::Range { start: 1, end: 4 }],
                },
            ]
        );
        assert_eq!(search_text("Élan\néclair", "éla").unwrap().len(), 1);
        assert_eq!(search_text("hello\nHELLO", "ELL").unwrap().len(), 1);
        assert_eq!(
            search_text("ell ell", "ell").unwrap()[0].match_ranges,
            vec![0..3, 4..7]
        );
    }

    #[test]
    fn empty_queries_and_invalid_regexes_are_safe() {
        assert_eq!(search_text("hello", "").unwrap(), Vec::new());
        assert!(search_text("hello", "[").is_err());
    }
}
