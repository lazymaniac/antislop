//! Setting the user's files aside, and putting them back when `main` could not
//! move.
use super::*;

use std::slice::from_ref;

impl LocalFiles {
    /// Make the files and their staged versions those of `main`.
    pub(super) fn set_aside(&self, worktree: &Path, main: &str) -> Result<()> {
        self.stage(worktree, main)?;
        self.write(worktree, main, &self.paths)
    }

    /// Undo `set_aside` after the update failed with `details`.
    pub(super) fn put_back(
        &self,
        worktree: &Path,
        main: &str,
        backup: &str,
        details: String,
    ) -> Result<SessionMergeOutcome> {
        self.restore(worktree, main).map_err(|error| {
            Error::Invalid(format!(
                "{details}. main has not moved, but some of your uncommitted changes could not be put back: {error}. They are kept in {backup}"
            ))
        })?;
        ok(worktree, &["update-ref", "-d", backup]).map_err(|error| {
            Error::Invalid(format!(
                "{details}. main has not moved and your uncommitted changes are back, but their backup {backup} could not be deleted: {error}"
            ))
        })?;
        Ok(SessionMergeOutcome::Failed { details })
    }

    /// Put the files and their staged versions back as they were read. The
    /// result depends on what differs in the end, not on the failures: Git also
    /// refuses to rewrite a file that never changed.
    fn restore(&self, worktree: &Path, main: &str) -> Result<()> {
        let mut failures: Vec<_> = self
            .stage(worktree, &self.index)
            .err()
            .into_iter()
            .collect();
        // Without the comparison, all of them may have changed.
        let changed = || self.changed(worktree, main).unwrap_or(self.paths.clone());
        if self.write(worktree, &self.commit, &changed()).is_err() {
            // One refused file can keep Git from writing the others.
            for path in changed() {
                failures.extend(self.write(worktree, &self.commit, from_ref(&path)).err());
            }
        }
        let mut left = self.differing(worktree, &["--cached", &self.index])?;
        left.extend(self.changed(worktree, main)?);
        if left.is_empty() {
            return Ok(());
        }
        let failures: Vec<_> = failures.iter().map(Error::to_string).collect();
        left.sort();
        left.dedup();
        Err(Error::Invalid(format!(
            "{} ({})",
            left.join(", "),
            failures.join("; ")
        )))
    }

    /// The files that are not on disk as they were read.
    fn changed(&self, worktree: &Path, main: &str) -> Result<Vec<String>> {
        let now = working_tree(worktree, main, &self.paths, &self.left_out)?;
        self.differing(worktree, &[&self.commit, &now])
    }

    /// Those of the files that `git diff` lists for `sides`.
    fn differing(&self, worktree: &Path, sides: &[&str]) -> Result<Vec<String>> {
        let arguments = [&["diff", "--name-only", "--no-renames", "-z"], sides].concat();
        let mut listed: Vec<_> = utf8_names(worktree, &arguments)?.into_iter().collect();
        listed.retain(|path| self.paths.contains(path));
        Ok(listed)
    }
}
