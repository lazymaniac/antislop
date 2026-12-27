//! Release of the checkouts and branches a completed session allocated.
use super::allocations::{Allocation, Names, entry_names};
use crate::hash;
use crate::lean::core::worktree::paths::worktree_directory;
use crate::lean::*;
use std::fs;

struct SessionCheckouts<'a> {
    conversation: &'a str,
    project: &'a Path,
    names: Names<'a>,
}

fn require_owned_checkout(project: &Path, path: &Path, branch: &str) -> Result<()> {
    require(
        !fs::symlink_metadata(path)?.file_type().is_symlink(),
        "allocated checkout is a symlink; preserved",
    )?;
    require(
        git::worktree_branch(path)? == branch,
        "allocated checkout changed branches; preserved",
    )?;
    require(
        git::worktree_project(path)?.canonicalize()?
            == git::worktree_project(project)?.canonicalize()?,
        "allocated checkout belongs to another repository; preserved",
    )
}

fn remove_keeping_history(project: &Path, path: &Path, outputs: &[String]) -> Result<()> {
    let snapshot = git::snapshot_with_artifacts(path, outputs, git::CommitPurpose::Checkpoint)?;
    // Keep the existing history-restore convention after dropping branch/worktree resources.
    git::keep_view_history(project, path, &snapshot)?;
    git::entries_ok(
        project,
        &["worktree", "remove", "--force", &path.to_string_lossy()],
    )?;
    Ok(())
}

fn delete_keeping_history(project: &Path, conversation: &str, branch: &str) -> Result<()> {
    let history = format!(
        "refs/antislop/session-history/{}/{}",
        hash(conversation.as_bytes()),
        hash(branch.as_bytes())
    );
    git::ok(project, &["update-ref", &history, branch])?;
    git::delete_branch(project, branch)
}

impl Core {
    /// Completed sessions retain commits as history refs and release every exact allocated checkout name.
    pub(in crate::lean::core) fn release_session_checkouts(
        &self,
        conversation: &str,
        project: &Path,
        tasks: &[Task],
    ) -> Result<bool> {
        let session = SessionCheckouts {
            conversation,
            project,
            names: Names::of(&self.store, &self.state, tasks)?,
        };
        if !self.release_session_directories(&session)? {
            return Ok(false);
        }
        self.release_session_branches(&session)?;
        Ok(true)
    }

    fn require_unpaused_cleanup(&self, conversation: &str) -> Result<()> {
        require(
            !self.store.paused(conversation)?,
            "session cleanup is paused; continue to resume cleanup",
        )
    }

    /// False when a leased checkout defers the rest of the cleanup.
    fn release_session_directories(&self, session: &SessionCheckouts<'_>) -> Result<bool> {
        for name in entry_names(&worktree_directory(&self.state)?)? {
            self.require_unpaused_cleanup(session.conversation)?;
            if let Some(owned) = session.names.allocation(&self.store, &name)?
                && !self.release_session_directory(session, &owned)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn release_session_directory(
        &self,
        session: &SessionCheckouts<'_>,
        owned: &Allocation,
    ) -> Result<bool> {
        let (project, path) = (session.project, &owned.path);
        if self.store.repair_pending(path) {
            return Ok(true);
        }
        let Some(_lease) = self.try_lease_worktree(path) else {
            return Ok(false);
        };
        require_owned_checkout(project, path, &owned.branch)?;
        let outputs = owned
            .task
            .map(|task| {
                self.store
                    .artifact_output_history(&session.names.tasks[task])
            })
            .transpose()?
            .unwrap_or_default();
        remove_keeping_history(project, path, &outputs)?;
        Ok(true)
    }

    fn release_session_branches(&self, session: &SessionCheckouts<'_>) -> Result<()> {
        let checked_out = if self.store.pending_repairs()?.is_empty() {
            Default::default()
        } else {
            git::checked_out_branches(session.project)?
        };
        for branch in git::branches(session.project, "antislop/")? {
            if checked_out
                .get(&format!("refs/heads/{branch}"))
                .is_some_and(|at| self.store.repair_pending(at))
            {
                continue;
            }
            self.require_unpaused_cleanup(session.conversation)?;
            if session.names.owns_branch(&self.store, &branch)? {
                delete_keeping_history(session.project, session.conversation, &branch)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
