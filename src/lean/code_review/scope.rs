//! Resolves what a code review covers into one fixed commit and the list of
//! its files, so every check reads the same content.

mod pending;
mod pin;
mod private;
mod select;
mod suggest;
mod symbol;
#[cfg(test)]
pub(super) mod tests;

use crate::{Result, invalid};
pub use pending::{Pending, pending};
pub use pin::Pin;
pub(in crate::lean) use private::Private;
pub(super) use select::collapse_dots;
pub(in crate::lean) use select::unread;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
pub use suggest::{Offered, Suggestion, Suggestions, suggest};

/// What the user asked to have reviewed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Project,
    /// Files and directories, relative to the project root.
    Paths(Vec<String>),
    /// The file that declares this name, or `path:name` where several do.
    Symbol(String),
    Commit(String),
    Range {
        from: String,
        to: String,
    },
    WorkingDiff,
}

impl Scope {
    /// Whether it names a change, which only a repository's history can tell.
    pub(in crate::lean) fn is_change(&self) -> bool {
        match self {
            Self::Commit(_) | Self::Range { .. } | Self::WorkingDiff => true,
            Self::Project | Self::Paths(_) | Self::Symbol(_) => false,
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project => write!(f, "project"),
            Self::Paths(paths) => write!(f, "paths [{}]", paths.join(", ")),
            Self::Symbol(name) => write!(f, "symbol `{name}`"),
            Self::Commit(commit) => write!(f, "commit `{commit}`"),
            Self::Range { from, to } => write!(f, "range `{from}..{to}`"),
            Self::WorkingDiff => write!(f, "working diff"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The commit that holds the content to review.
    pub commit: String,
    /// What a change is compared with; `None` when the scope is not a change.
    pub base: Option<String>,
    pub files: Vec<ScopeFile>,
    pub skipped: Vec<Skipped>,
    /// Lines of all `files`.
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeFile {
    pub path: String,
    pub bytes: u64,
    pub lines: usize,
    /// Size of each line with its line break, to split a large file.
    pub line_bytes: Vec<usize>,
}

impl ScopeFile {
    /// A file of `bytes` bytes that reads as `text`.
    pub fn new(path: &str, bytes: u64, text: &str) -> Self {
        let line_bytes: Vec<usize> = text.split_inclusive('\n').map(str::len).collect();
        Self {
            path: path.to_owned(),
            bytes,
            lines: line_bytes.len(),
            line_bytes,
        }
    }
}

/// A file of the scope that is not reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
    pub unreadable: bool,
}

/// Leaves the working tree, index, HEAD and branch as they are.
pub fn resolve(project: &Path, scope: &Scope) -> Result<Resolved> {
    select::resolve(project, scope)
        .map_err(|error| invalid(format!("review scope {scope}: {error}")))
}
