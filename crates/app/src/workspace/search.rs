use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use editor::read_text_file_bounded;
use globset::Glob;
use ignore::WalkBuilder;

use super::workspace_walk;
use crate::search::{
    SearchCandidate, SearchCandidateSet, SearchCandidates, SearchLimits, SearchQuery, SearchScope,
    SearchTextSource,
};

#[derive(Debug, Clone)]
pub struct WorkspaceSearchCandidates {
    root: PathBuf,
}

impl WorkspaceSearchCandidates {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct WorkspaceTextSource;

impl SearchCandidates for WorkspaceSearchCandidates {
    fn candidates(
        &mut self,
        query: &SearchQuery,
        limits: SearchLimits,
    ) -> Result<SearchCandidateSet, String> {
        let root = std::fs::canonicalize(&self.root).map_err(|error| error.to_string())?;
        let glob = query
            .glob
            .as_deref()
            .map(|pattern| {
                Glob::new(pattern)
                    .map(|glob| glob.compile_matcher())
                    .map_err(|error| error.to_string())
            })
            .transpose()?;
        let (root, path, include_ignored, ignored_excluded) = match &query.scope {
            SearchScope::Workspace => (root.clone(), root, false, true),
            SearchScope::IncludeIgnored => (root.clone(), root, true, false),
            SearchScope::ExplicitPath(relative) => {
                let path = resolve(&root, relative)?;
                (root, path, true, false)
            }
        };
        if path.is_file() {
            let display = display(&root, &path);
            let entries = glob
                .as_ref()
                .is_none_or(|glob| glob.is_match(&display))
                .then_some(candidate(&root, path))
                .into_iter()
                .collect();
            return Ok(SearchCandidateSet {
                entries,
                ignored_excluded,
                truncated: false,
            });
        }
        if !path.is_dir() {
            return Err("not a text file or directory".to_string());
        }
        let mut walk = scoped_walk(&path, include_ignored);
        walk.sort_by_file_path(|left, right| left.cmp(right));
        let mut entries = walk
            .build()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.depth() > 0 && entry.file_type().is_some_and(|kind| kind.is_file())
            })
            .map(|entry| entry.into_path())
            .map(|path| candidate(&root, path))
            .filter(|candidate| {
                glob.as_ref()
                    .is_none_or(|glob| glob.is_match(&candidate.display))
            })
            .take(limits.max_scan_files.saturating_add(1))
            .collect::<Vec<_>>();
        let truncated = entries.len() > limits.max_scan_files;
        entries.truncate(limits.max_scan_files);
        Ok(SearchCandidateSet {
            entries,
            ignored_excluded,
            truncated,
        })
    }
}

impl SearchTextSource for WorkspaceTextSource {
    fn text<'a>(
        &'a mut self,
        path: &SearchCandidate,
        max_bytes: u64,
    ) -> Result<Cow<'a, str>, String> {
        read_text_file_bounded(&path.path, max_bytes)
            .map(Cow::Owned)
            .map_err(|error| error.to_string())
    }
}

fn candidate(root: &Path, path: PathBuf) -> SearchCandidate {
    let display = display(root, &path);
    SearchCandidate { path, display }
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn resolve(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    if relative.as_os_str().is_empty() || relative.is_absolute() {
        return Err("path must be workspace-relative".to_string());
    }
    let path = std::fs::canonicalize(root.join(relative)).map_err(|error| error.to_string())?;
    path.starts_with(root)
        .then_some(path)
        .ok_or_else(|| "path escapes the workspace".to_string())
}

fn scoped_walk(root: &Path, include_ignored: bool) -> WalkBuilder {
    if !include_ignored {
        return workspace_walk(root);
    }
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .parents(true)
        .ignore(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .require_git(false)
        .filter_entry(|entry| entry.depth() == 0 || entry.file_name() != ".git");
    builder
}

#[cfg(test)]
mod tests;
