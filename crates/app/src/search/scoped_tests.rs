use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[derive(Default)]
struct FakeCandidates {
    names: Vec<String>,
    ignored_excluded: bool,
    truncated: bool,
}

impl SearchCandidates for FakeCandidates {
    fn candidates(
        &mut self,
        _query: &SearchQuery,
        _limits: SearchLimits,
    ) -> Result<SearchCandidateSet, String> {
        Ok(SearchCandidateSet {
            entries: self
                .names
                .iter()
                .map(|name| SearchCandidate {
                    path: PathBuf::from(name),
                    display: name.clone(),
                })
                .collect(),
            ignored_excluded: self.ignored_excluded,
            truncated: self.truncated,
        })
    }
}

#[derive(Default)]
struct FakeSource {
    texts: BTreeMap<String, String>,
    errors: BTreeSet<String>,
    reads: Vec<String>,
}

impl FakeSource {
    fn with_text(name: &str, text: &str) -> Self {
        Self {
            texts: BTreeMap::from([(name.to_string(), text.to_string())]),
            ..Self::default()
        }
    }
}

impl SearchTextSource for FakeSource {
    fn text<'a>(
        &'a mut self,
        path: &SearchCandidate,
        _max_bytes: u64,
    ) -> Result<Cow<'a, str>, String> {
        self.reads.push(path.display.clone());
        if self.errors.contains(&path.display) {
            return Err("read failed".to_string());
        }
        self.texts
            .get(&path.display)
            .cloned()
            .map(Cow::Owned)
            .ok_or_else(|| "not a text file".to_string())
    }
}

fn limits() -> SearchLimits {
    SearchLimits {
        max_scan_files: 10,
        max_scan_bytes: 1_000,
        max_file_bytes: 100,
        max_matches: 50,
        max_output_bytes: 1_000,
    }
}

fn query() -> SearchQuery {
    SearchQuery {
        query: "match".to_string(),
        scope: SearchScope::Workspace,
        glob: None,
        context_lines: 0,
    }
}

fn candidates(names: &[&str]) -> FakeCandidates {
    FakeCandidates {
        names: names.iter().map(|name| name.to_string()).collect(),
        ..FakeCandidates::default()
    }
}

#[test]
fn report_preserves_match_rows_and_scope_metadata() {
    let mut candidates = candidates(&["app.ts"]);
    candidates.ignored_excluded = true;
    let mut source = FakeSource::with_text("app.ts", "before\nmatch\nafter");

    let report = search(&query(), &mut candidates, &mut source, limits()).unwrap();

    assert!(report.ignored_excluded);
    assert_eq!(report.matched, 1);
    assert_eq!(report.content(), "app.ts:2:match\n");
    assert!(report.truncated.is_empty());
}

#[test]
fn explicit_source_errors_are_terminal_but_workspace_errors_are_counted() {
    let mut explicit_query = query();
    explicit_query.scope = SearchScope::ExplicitPath(PathBuf::from("bad.ts"));
    let mut explicit_candidates = candidates(&["bad.ts"]);
    let mut explicit_source = FakeSource {
        errors: BTreeSet::from(["bad.ts".to_string()]),
        ..FakeSource::default()
    };

    let explicit = search(
        &explicit_query,
        &mut explicit_candidates,
        &mut explicit_source,
        limits(),
    );
    assert_eq!(explicit, Err("read failed".to_string()));

    let mut workspace_candidates = candidates(&["bad.ts"]);
    let mut workspace_source = FakeSource {
        errors: BTreeSet::from(["bad.ts".to_string()]),
        ..FakeSource::default()
    };
    let report = search(
        &query(),
        &mut workspace_candidates,
        &mut workspace_source,
        limits(),
    )
    .unwrap();
    assert_eq!(report.skipped_files, 1);
    assert!(report.is_empty());
}

#[test]
fn truncated_candidate_list_still_searches_admitted_files() {
    let mut candidates = candidates(&["dependency.ts"]);
    candidates.truncated = true;
    let mut source = FakeSource::with_text("dependency.ts", "match");

    let report = search(&query(), &mut candidates, &mut source, limits()).unwrap();

    assert_eq!(report.content(), "dependency.ts:1:match\n");
    assert_eq!(report.truncated, BTreeSet::from([SearchTruncation::Files]));
}

#[test]
fn additional_match_proves_truncation_and_stops_later_source_reads() {
    let mut candidates = candidates(&["first.ts", "second.ts", "third.ts"]);
    let mut source = FakeSource::with_text("first.ts", "match");
    source
        .texts
        .insert("second.ts".to_string(), "match".to_string());
    source
        .texts
        .insert("third.ts".to_string(), "match".to_string());
    let limits = SearchLimits {
        max_matches: 1,
        ..limits()
    };

    let report = search(&query(), &mut candidates, &mut source, limits).unwrap();

    assert_eq!(report.matched, 1);
    assert_eq!(source.reads, ["first.ts", "second.ts"]);
    assert_eq!(
        report.truncated,
        BTreeSet::from([SearchTruncation::Matches])
    );
}

#[test]
fn output_and_total_byte_limits_are_explicit() {
    let mut output_candidates = candidates(&["large.ts"]);
    let mut output_source = FakeSource::with_text("large.ts", "match");
    let output_limits = SearchLimits {
        max_output_bytes: 2,
        ..limits()
    };
    let report = search(
        &query(),
        &mut output_candidates,
        &mut output_source,
        output_limits,
    )
    .unwrap();
    assert!(report.is_empty());
    assert_eq!(report.truncated, BTreeSet::from([SearchTruncation::Output]));

    let mut byte_candidates = candidates(&["large.ts"]);
    let mut byte_source = FakeSource::with_text("large.ts", "match");
    let byte_limits = SearchLimits {
        max_scan_bytes: 2,
        ..limits()
    };
    let report = search(
        &query(),
        &mut byte_candidates,
        &mut byte_source,
        byte_limits,
    )
    .unwrap();
    assert!(report.is_empty());
    assert_eq!(report.truncated, BTreeSet::from([SearchTruncation::Bytes]));
}

#[test]
fn empty_query_is_rejected_before_candidate_work() {
    let mut candidates = candidates(&[]);
    let mut source = FakeSource::default();
    let query = SearchQuery {
        query: String::new(),
        ..query()
    };

    assert!(search(&query, &mut candidates, &mut source, limits()).is_err());
}
