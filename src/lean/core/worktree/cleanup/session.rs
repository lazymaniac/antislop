//! Release of the checkouts and branches a completed session allocated.
use super::checkout_kind;
use crate::hash;
use crate::lean::core::plan::helpers::legacy_base_name;
use crate::lean::core::worktree::paths::{task_path_component, worktree_directory};
use crate::lean::store::runtime_names::{CheckoutIdentity, Namespace};
use crate::lean::*;
use std::collections::HashSet;
use std::fs;

struct SessionCheckouts<'a> {
    conversation: &'a str,
    project: &'a Path,
    tasks: &'a [Task],
    scratch: HashSet<String>,
}

struct OwnedDirectory<'a> {
    /// Absent for a scratch checkout, which delivers no artifacts.
    task: Option<&'a Task>,
    branch: String,
}

impl<'a> SessionCheckouts<'a> {
    fn owner(&self, store: &Store, name: &str) -> Result<Option<&'a Task>> {
        let identity = store.checkout_identity(name)?;
        Ok(identity.and_then(|identity| {
            self.tasks
                .iter()
                .find(|task| checkout_kind(&identity, task).is_some())
        }))
    }

    fn directory(&self, store: &Store, name: &str) -> Result<Option<OwnedDirectory<'a>>> {
        if let Some(task) = self.owner(store, name)? {
            return Ok(Some(OwnedDirectory {
                task: Some(task),
                branch: format!("antislop/{name}"),
            }));
        }
        Ok(self.scratch.contains(name).then(|| OwnedDirectory {
            task: None,
            branch: format!("antislop/combine-{name}"),
        }))
    }

    fn owns_branch(&self, store: &Store, branch: &str) -> Result<bool> {
        let scratch = branch.strip_prefix("antislop/combine-");
        Ok(self
            .owner(store, branch.trim_start_matches("antislop/"))?
            .is_some()
            || scratch.is_some_and(|name| self.scratch.contains(name)))
    }
}

/// Only looks names up: a cleanup is retried every second, so it must neither
/// register a row nor start Git for a task that never had a scratch checkout.
pub(in crate::lean::core) fn scratch_names(
    store: &Store,
    tasks: &[Task],
) -> Result<HashSet<String>> {
    let mut names = HashSet::new();
    for task in tasks {
        task_path_component(&task.id)?;
        if let Some(spec) = task.spec["id"].as_str() {
            let identity = CheckoutIdentity::base(&task.plan_id, spec);
            let registered = store.runtime_name_of(Namespace::Checkout, &identity)?;
            names.insert(
                registered
                    .map_or_else(|| legacy_base_name(&task.plan_id, spec), |owner| owner.name),
            );
        }
    }
    Ok(names)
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
    git::ok(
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
            tasks,
            scratch: scratch_names(&self.store, tasks)?,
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
        let directory = worktree_directory(&self.state)?;
        if !directory.exists() {
            return Ok(true);
        }
        for entry in fs::read_dir(&directory)? {
            self.require_unpaused_cleanup(session.conversation)?;
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(owned) = session.directory(&self.store, &name)?
                && !self.release_session_directory(session.project, &entry.path(), &owned)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn release_session_directory(
        &self,
        project: &Path,
        path: &Path,
        owned: &OwnedDirectory<'_>,
    ) -> Result<bool> {
        if self.store.repair_pending(path) {
            return Ok(true);
        }
        let Some(_lease) = self.try_lease_worktree(path) else {
            return Ok(false);
        };
        require_owned_checkout(project, path, &owned.branch)?;
        let outputs = owned
            .task
            .map(|task| self.store.artifact_output_history(task))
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
            if session.owns_branch(&self.store, &branch)? {
                delete_keeping_history(session.project, session.conversation, &branch)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
