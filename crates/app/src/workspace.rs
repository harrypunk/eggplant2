use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use ignore::WalkBuilder;

const BUILT_IN_IGNORED_NAMES: &[&str] = &[".git", "node_modules", "__pycache__"];

/// Shared ignore policy for explorer, picker, search, and agent traversal.
pub fn is_built_in_ignored(name: &OsStr) -> bool {
    BUILT_IN_IGNORED_NAMES
        .iter()
        .any(|ignored| name == OsStr::new(ignored))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTarget {
    relative: PathBuf,
    directory: bool,
}

impl CreateTarget {
    pub fn parse(input: &str) -> Result<Self, String> {
        Ok(Self {
            relative: parse_relative_path(input)?,
            directory: input.ends_with('/'),
        })
    }

    pub fn relative(&self) -> &Path {
        &self.relative
    }

    pub fn is_directory(&self) -> bool {
        self.directory
    }
}

pub fn parse_relative_path(input: &str) -> Result<PathBuf, String> {
    if input.is_empty() {
        return Err("Enter a workspace-relative path".to_string());
    }
    let path = Path::new(input);
    if path.is_absolute() {
        return Err("Use a path relative to the workspace".to_string());
    }

    let mut relative = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("The path must stay within the workspace".to_string());
            }
        }
    }
    if relative.as_os_str().is_empty() {
        return Err("Enter a workspace-relative path".to_string());
    }
    Ok(relative)
}

/// Traverse the fixed workspace with the shared ignore policy.
pub fn workspace_walk(root: &Path) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .parents(true)
        .ignore(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(false)
        .require_git(false)
        .filter_entry(|entry| entry.depth() == 0 || !is_built_in_ignored(entry.file_name()));
    builder
}
