//! What of a reviewed scope is not committed yet.

use super::{Resolved, Scope};
use crate::Result;
use crate::lean::git;
use std::collections::HashSet;
use std::path::Path;

/// Reviewed files that differ from HEAD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// HEAD holds them with other content.
    pub uncommitted: usize,
    /// HEAD does not hold them.
    pub new: usize,
}

/// Compares the snapshot with its parent, HEAD at the time it was taken.
/// `None` for a commit or range, which takes nothing from the working tree.
pub fn pending(project: &Path, scope: &Scope, resolved: &Resolved) -> Result<Option<Pending>> {
    if matches!(scope, Scope::Commit(_) | Scope::Range { .. }) {
        return Ok(None);
    }
    let head = format!("{}^", resolved.commit);
    let changed = git::changed_below(project, &head, &resolved.commit)?;
    let changed: HashSet<String> = changed.into_iter().collect();
    let held = git::tree_files(project, &head)?;
    let held: HashSet<String> = held.into_iter().map(|file| file.path).collect();
    let mut found = Pending {
        uncommitted: 0,
        new: 0,
    };
    let files = resolved.files.iter().map(|file| &file.path);
    for path in files.filter(|path| changed.contains(*path)) {
        match held.contains(path) {
            true => found.uncommitted += 1,
            false => found.new += 1,
        }
    }
    Ok(Some(found))
}
