use super::*;

fn limits(max_scan_files: usize) -> SearchLimits {
    SearchLimits {
        max_scan_files,
        max_scan_bytes: 1_000_000,
        max_file_bytes: 100_000,
        max_matches: 50,
        max_output_bytes: 50_000,
    }
}

fn query(scope: SearchScope) -> SearchQuery {
    SearchQuery {
        query: "match".to_string(),
        scope,
        glob: None,
        context_lines: 0,
    }
}

fn write_fixture(root: &Path) {
    std::fs::write(root.join("app.ts"), "match").unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::create_dir_all(root.join("node_modules/package/docs")).unwrap();
    std::fs::write(root.join("node_modules/package/index.ts"), "match").unwrap();
    std::fs::write(root.join("node_modules/package/docs/guide.md"), "match").unwrap();
    std::fs::create_dir(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "match secret").unwrap();
}

fn candidates(root: &Path, query: &SearchQuery, max_files: usize) -> SearchCandidateSet {
    WorkspaceSearchCandidates::new(root.to_path_buf())
        .candidates(query, limits(max_files))
        .unwrap()
}

#[test]
fn default_scope_preserves_human_ignore_policy() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let result = candidates(directory.path(), &query(SearchScope::Workspace), 10);

    assert!(result.ignored_excluded);
    let paths = result
        .entries
        .iter()
        .map(|entry| entry.display.as_str())
        .collect::<Vec<_>>();
    assert!(paths.contains(&"app.ts"));
    assert!(!paths.iter().any(|path| path.starts_with("node_modules")));
    assert!(!paths.iter().any(|path| path.starts_with(".git/")));
}

#[test]
fn explicit_dependency_directory_and_file_include_ignored_content() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let directory_result = candidates(
        directory.path(),
        &query(SearchScope::ExplicitPath(PathBuf::from(
            "node_modules/package",
        ))),
        10,
    );
    assert!(
        directory_result
            .entries
            .iter()
            .any(|entry| { entry.display == "node_modules/package/docs/guide.md" })
    );
    assert!(!directory_result.ignored_excluded);

    let file_result = candidates(
        directory.path(),
        &query(SearchScope::ExplicitPath(PathBuf::from(
            "node_modules/package/index.ts",
        ))),
        10,
    );
    assert_eq!(file_result.entries.len(), 1);
    assert_eq!(
        file_result.entries[0].display,
        "node_modules/package/index.ts"
    );
}

#[test]
fn include_ignored_still_excludes_git_internals_and_glob_narrows_results() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());
    let mut query = query(SearchScope::IncludeIgnored);
    query.glob = Some("**/*.md".to_string());

    let result = candidates(directory.path(), &query, 10);

    assert_eq!(result.entries.len(), 1);
    assert_eq!(
        result.entries[0].display,
        "node_modules/package/docs/guide.md"
    );
    assert!(!result.ignored_excluded);
}

#[test]
fn candidate_limit_is_explicit_and_workspace_text_is_bounded() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let result = candidates(directory.path(), &query(SearchScope::IncludeIgnored), 1);

    assert!(result.truncated);
    assert_eq!(result.entries.len(), 1);
    let mut source = WorkspaceTextSource;
    let text = source.text(&result.entries[0], 100).unwrap();
    let expected = std::fs::read_to_string(&result.entries[0].path).unwrap();
    assert_eq!(text, expected);
}

#[test]
fn explicit_paths_cannot_escape_the_workspace() {
    let directory = tempfile::tempdir().unwrap();
    write_fixture(directory.path());

    let result = WorkspaceSearchCandidates::new(directory.path().to_path_buf()).candidates(
        &query(SearchScope::ExplicitPath(PathBuf::from("../outside"))),
        limits(10),
    );

    assert!(result.is_err());
}
