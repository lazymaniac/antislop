//! Task-owned cleanup after execution and revisions; busy views are retried.
use crate::lean::core::plan::helpers::writer_base_scratch;
use crate::lean::core::task::runtime;
#[cfg(test)]
use crate::lean::core::worktree::paths::task_view_paths;
use crate::lean::core::worktree::paths::{is_foreign_checkout, release_view, task_path_component};
use crate::lean::store::runtime_names::{CheckoutIdentity, Namespace};
use crate::lean::*;

/// A checkout lease excludes cleanup from every in-flight checkout user.
pub(in crate::lean) struct WorktreeLease<'a> {
    core: &'a Core,
    path: PathBuf,
}
impl Drop for WorktreeLease<'_> {
    fn drop(&mut self) {
        if let Ok(mut leases) = self.core.worktrees.leases.lock() {
            if let Some(state) = leases.get_mut(&self.path) {
                state.leased = false;
                if state.pins == 0 {
                    leases.remove(&self.path);
                }
            }
            self.core.worktrees.lease_changed.notify_all();
        }
    }
}

#[derive(Default)]
pub(in crate::lean) struct WorktreeLeaseState {
    leased: bool,
    pins: usize,
}

/// A cold native-session launch pins its checkout without holding scheduler locks.
pub(in crate::lean) struct WorktreePin<'a> {
    core: &'a Core,
    path: PathBuf,
}

impl Drop for WorktreePin<'_> {
    fn drop(&mut self) {
        if let Ok(mut leases) = self.core.worktrees.leases.lock()
            && let Some(state) = leases.get_mut(&self.path)
        {
            state.pins -= 1;
            if !state.leased && state.pins == 0 {
                leases.remove(&self.path);
            }
            self.core.worktrees.lease_changed.notify_all();
        }
    }
}

impl Core {
    #[cfg(test)]
    pub(in crate::lean) fn lease_worktree(&self, path: &Path) -> WorktreeLease<'_> {
        let mut leases = self.worktrees.leases.lock().expect("worktree leases mutex");
        while leases.contains_key(path) {
            leases = self
                .worktrees
                .lease_changed
                .wait(leases)
                .expect("worktree leases mutex");
        }
        leases.entry(path.to_path_buf()).or_default().leased = true;
        WorktreeLease {
            core: self,
            path: path.to_path_buf(),
        }
    }

    pub(in crate::lean) fn wait_for_worktree_available(
        &self,
        paths: &std::collections::HashSet<PathBuf>,
        cancel: &AtomicBool,
    ) -> bool {
        let mut leases = self.worktrees.leases.lock().expect("worktree leases mutex");
        while paths.iter().all(|path| leases.contains_key(path)) && !cancel.load(Ordering::SeqCst) {
            leases = self
                .worktrees
                .lease_changed
                .wait_timeout(leases, std::time::Duration::from_millis(100))
                .expect("worktree leases mutex")
                .0;
        }
        !cancel.load(Ordering::SeqCst)
    }

    pub(in crate::lean) fn try_lease_worktree(&self, path: &Path) -> Option<WorktreeLease<'_>> {
        let mut leases = self.worktrees.leases.lock().expect("worktree leases mutex");
        if leases.contains_key(path) {
            return None;
        }
        leases.entry(path.to_path_buf()).or_default().leased = true;
        Some(WorktreeLease {
            core: self,
            path: path.to_path_buf(),
        })
    }

    pub(in crate::lean) fn try_pin_worktree(&self, path: &Path) -> Option<WorktreePin<'_>> {
        let mut leases = self.worktrees.leases.lock().expect("worktree leases mutex");
        let state = leases.entry(path.to_path_buf()).or_default();
        if state.leased {
            return None;
        }
        state.pins += 1;
        Some(WorktreePin {
            core: self,
            path: path.to_path_buf(),
        })
    }

    pub(in crate::lean) fn try_task_worktree_lease(
        &self,
        task: &Task,
    ) -> Result<(bool, Option<WorktreeLease<'_>>)> {
        let path = self.task_worktree_path(task)?;
        match path.as_deref() {
            None => Ok((false, None)),
            Some(path) => Ok((true, self.try_lease_worktree(path))),
        }
    }

    #[cfg(test)]
    pub(in crate::lean) fn task_worktree_lease(
        &self,
        task: &Task,
    ) -> Result<Option<WorktreeLease<'_>>> {
        Ok(self
            .task_worktree_path(task)?
            .as_deref()
            .map(|path| self.lease_worktree(path)))
    }

    pub(in crate::lean) fn task_worktree_path(&self, task: &Task) -> Result<Option<PathBuf>> {
        let contract: tasks::TaskContract = serde_json::from_value(task.spec.clone())?;
        let path = if let Some(owner_id) = contract.options_for.as_deref() {
            self.store
                .task_in_plan_by_id(&task.plan_id, owner_id)?
                .map(|owner| crate::lean::core::worktree::paths::worktree_path(&self.state, &owner))
                .transpose()?
        } else if contract.change_kind.has_delivery() {
            Some(crate::lean::core::worktree::paths::worktree_path(
                &self.state,
                task,
            )?)
        } else {
            None
        };
        Ok(path)
    }

    pub(in crate::lean) fn queue_worktree_cleanup(&self, task: &str) {
        self.worktrees
            .cleanup
            .lock()
            .expect("worktree cleanup mutex")
            .insert(task.into());
    }

    pub(in crate::lean) fn drain_worktree_cleanup(&self) {
        let pending = std::mem::take(
            &mut *self
                .worktrees
                .cleanup
                .lock()
                .expect("worktree cleanup mutex"),
        );
        for id in pending {
            match self.cleanup_task_worktrees(&id) {
                Ok(false) => self.queue_worktree_cleanup(&id),
                Ok(true) => {}
                Err(error) => {
                    self.cleanup_notice(&id, &error);
                    self.queue_worktree_cleanup(&id);
                }
            }
        }
    }

    /// Retire obsolete legacy read-only views before a task uses its stable path.
    #[cfg(test)]
    fn release_task_views_with_hook(
        &self,
        id: &str,
        keep: Option<&Path>,
        mut before_external_cleanup: impl FnMut(),
    ) {
        let result = task_view_paths(&self.store, &self.state, id, keep).map(|paths| {
            let mut first_error = None;
            for path in paths {
                let Some(_lease) = self.try_lease_worktree(&path) else {
                    self.queue_worktree_cleanup(id);
                    continue;
                };
                before_external_cleanup();
                match self.cleanup_view_path(&path) {
                    Ok(false) => self.queue_worktree_cleanup(id),
                    Ok(true) => {}
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
            first_error
        });
        if let Ok(Some(error)) = result {
            self.cleanup_notice(id, &error);
        } else if let Err(error) = result {
            self.cleanup_notice(id, &error);
        }
    }

    #[cfg(test)]
    fn cleanup_view_path(&self, path: &Path) -> Result<bool> {
        require(
            git::is_clean(path),
            &format!(
                "worktree {} has uncommitted files; preserved",
                path.display()
            ),
        )?;
        if !self.native.retire_directory(path)? {
            return Ok(false);
        }
        release_view(path)?;
        Ok(true)
    }

    /// Completed sessions retain commits as history refs and release every exact allocated checkout name.
    pub(in crate::lean::core) fn release_session_checkouts(
        &self,
        conversation: &str,
        project: &Path,
        tasks: &[Task],
    ) -> Result<bool> {
        let mut scratch = std::collections::HashMap::new();
        for task in tasks {
            task_path_component(&task.id)?;
            if let Some(id) = task.spec["id"].as_str() {
                let path =
                    writer_base_scratch(&self.store, &self.state, project, &task.plan_id, id)?;
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                scratch.insert(name.clone(), format!("antislop/combine-{name}"));
            }
        }
        let directory = crate::lean::core::worktree::paths::worktree_directory(&self.state)?;
        if directory.exists() {
            for entry in std::fs::read_dir(&directory)? {
                require(
                    !self.store.paused(conversation)?,
                    "session cleanup is paused; continue to resume cleanup",
                )?;
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let mut task = None;
                for candidate in tasks {
                    if checkout_kind_for_task(&self.store, &name, candidate)?.is_some() {
                        task = Some(candidate);
                        break;
                    }
                }
                let expected = match (task, scratch.get(&name)) {
                    (Some(_), _) => format!("antislop/{name}"),
                    (_, Some(branch)) => branch.clone(),
                    _ => continue,
                };
                let path = entry.path();
                if self.store.repair_pending(&path) {
                    continue;
                }
                let Some(_lease) = self.try_lease_worktree(&path) else {
                    return Ok(false);
                };
                require(
                    !std::fs::symlink_metadata(&path)?.file_type().is_symlink(),
                    "allocated checkout is a symlink; preserved",
                )?;
                require(
                    git::worktree_branch(&path)? == expected,
                    "allocated checkout changed branches; preserved",
                )?;
                require(
                    git::worktree_project(&path)?.canonicalize()?
                        == git::worktree_project(project)?.canonicalize()?,
                    "allocated checkout belongs to another repository; preserved",
                )?;
                let outputs = task
                    .map(|task| self.store.artifact_output_history(task))
                    .transpose()?
                    .unwrap_or_default();
                let snapshot =
                    git::snapshot_with_artifacts(&path, &outputs, git::CommitPurpose::Checkpoint)?;
                // Keep the existing history-restore convention after dropping branch/worktree resources.
                git::ok(
                    project,
                    &[
                        "update-ref",
                        &format!(
                            "refs/antislop/view-history/{}",
                            crate::hash(path.as_os_str().as_encoded_bytes())
                        ),
                        &snapshot,
                    ],
                )?;
                git::ok(
                    project,
                    &["worktree", "remove", "--force", &path.to_string_lossy()],
                )?;
            }
        }
        let checked_out = if self.store.pending_repairs()?.is_empty() {
            Default::default()
        } else {
            git::checked_out_branches(project)?
        };
        for branch in git::branches(project, "antislop/")? {
            if checked_out
                .get(&format!("refs/heads/{branch}"))
                .is_some_and(|at| self.store.repair_pending(at))
            {
                continue;
            }
            require(
                !self.store.paused(conversation)?,
                "session cleanup is paused; continue to resume cleanup",
            )?;
            let name = branch.trim_start_matches("antislop/");
            let mut owned = false;
            for task in tasks {
                if checkout_kind_for_task(&self.store, name, task)?.is_some() {
                    owned = true;
                    break;
                }
            }
            if owned || scratch.values().any(|expected| expected == &branch) {
                let history = format!(
                    "refs/antislop/session-history/{}/{}",
                    crate::hash(conversation.as_bytes()),
                    crate::hash(branch.as_bytes())
                );
                git::ok(project, &["update-ref", &history, &branch])?;
                git::delete_branch(project, &branch)?;
            }
        }
        Ok(true)
    }

    fn cleanup_task_worktrees(&self, id: &str) -> Result<bool> {
        self.cleanup_task_worktrees_with_hook(id, || {})
    }

    fn cleanup_task_worktrees_with_hook(
        &self,
        id: &str,
        mut before_external_cleanup: impl FnMut(),
    ) -> Result<bool> {
        task_path_component(id)?;
        let directory = crate::lean::core::worktree::paths::worktree_directory(&self.state)?;
        // Filesystem enumeration and generation pruning can block independently
        // of graph edits, so collect names before briefly reserving candidates.
        let entries = if directory.exists() {
            std::fs::read_dir(&directory)?
                .map(|entry| {
                    entry.map(|entry| {
                        (
                            entry.file_name().to_string_lossy().into_owned(),
                            entry.path(),
                        )
                    })
                })
                .collect::<std::io::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let (task, candidates, reservation_blocked) = {
            let _graph = self.locks.graph();
            if self.activity.task_running(id) {
                return Ok(false);
            }
            let Some(task) = self.store.task_by_id(id)? else {
                return Ok(true);
            };
            let mut candidates = Vec::new();
            let mut reservation_blocked = false;
            for (name, path) in entries {
                let Some(kind) = checkout_kind_for_task(&self.store, &name, &task)? else {
                    continue;
                };
                if !eligible(&task, kind) || self.store.repair_pending(&path) {
                    continue;
                }
                let Some(lease) = self.try_lease_worktree(&path) else {
                    reservation_blocked = true;
                    continue;
                };
                candidates.push((name, path, kind, lease));
            }
            (task, candidates, reservation_blocked)
        };
        runtime::prune_settled_generations(&self.store, &self.state, &task)?;
        let mut complete = !reservation_blocked;
        let mut first_error = None;
        for (name, path, kind, _lease) in candidates {
            before_external_cleanup();
            // A replacement path or symlink is never followed or removed.
            let result = (|| {
                require(
                    !std::fs::symlink_metadata(&path)?.file_type().is_symlink(),
                    "task worktree path is a symlink; preserved",
                )?;
                require(
                    !is_foreign_checkout(&self.store, &task, &path)?,
                    "task worktree belongs to another repository; preserved",
                )?;
                // Recheck eligibility under the graph lock while the path lease
                // prevents a new writer or pin from reaching this checkout.
                let still_eligible = {
                    let _graph = self.locks.graph();
                    self.store
                        .task_by_id(id)?
                        .is_some_and(|current| eligible(&current, kind))
                        && !self.activity.task_running(id)
                };
                if !still_eligible {
                    return Ok(false);
                }
                require(
                    git::is_clean(&path),
                    &format!(
                        "worktree {} has uncommitted files; preserved",
                        path.display()
                    ),
                )?;
                if !self.native.retire_directory(&path)? {
                    return Ok(false);
                }
                if matches!(kind, CheckoutKind::ReadOnlyView { .. }) {
                    release_view(&path)?;
                } else {
                    let project = git::worktree_project(&path)?;
                    git::remove_clean_writer(
                        &project,
                        &path,
                        &format!("antislop/{name}"),
                        &self.store.artifact_output_history(&task)?,
                    )?;
                }
                Ok(true)
            })();
            match result {
                Ok(done) => complete &= done,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if let Some(error) = first_error {
            self.cleanup_notice(id, &error);
        } else {
            self.worktrees
                .cleanup_notes
                .lock()
                .expect("worktree cleanup notes mutex")
                .remove(id);
        }
        Ok(complete)
    }

    fn cleanup_notice(&self, id: &str, error: &Error) {
        let text = error.to_string();
        let mut notes = self
            .worktrees
            .cleanup_notes
            .lock()
            .expect("worktree cleanup notes mutex");
        if notes.get(id) == Some(&text) {
            return;
        }
        notes.insert(id.into(), text);
        drop(notes);
        if let Ok(Some(task)) = self.store.task_by_id(id)
            && let Ok(conversation) = self.store.plan_conversation(&task.plan_id)
        {
            self.notice(
                &conversation,
                &format!("worktree cleanup for task {id}: {error}"),
            );
        }
    }
}

#[derive(Clone, Copy)]
enum CheckoutKind {
    StableWriter,
    LegacyWriter { generation: i64 },
    ReadOnlyView { generation: i64, round: Option<u32> },
}

fn checkout_kind(identity: &CheckoutIdentity, task: &Task) -> Option<CheckoutKind> {
    match identity {
        CheckoutIdentity::Task {
            plan,
            task: owner_task,
        } if plan == &task.plan_id && owner_task == &task.id => Some(CheckoutKind::StableWriter),
        CheckoutIdentity::Writer {
            task: owner_task,
            generation,
        } if owner_task == &task.id => Some(CheckoutKind::LegacyWriter {
            generation: *generation,
        }),
        CheckoutIdentity::View {
            task: owner_task,
            kind,
            generation,
            round,
        } if owner_task == &task.id => match kind.as_str() {
            "review" => Some(CheckoutKind::ReadOnlyView {
                generation: *generation,
                round: Some(*round),
            }),
            "observation" => Some(CheckoutKind::ReadOnlyView {
                generation: *generation,
                round: None,
            }),
            _ => None,
        },
        _ => None,
    }
}

fn checkout_kind_for_task(store: &Store, name: &str, task: &Task) -> Result<Option<CheckoutKind>> {
    let Some(owner) = store.runtime_name_owner(Namespace::Checkout, name)? else {
        return Ok(None);
    };
    let Some(identity) = CheckoutIdentity::decode(&owner.identity) else {
        return Ok(None);
    };
    Ok(checkout_kind(&identity, task))
}

fn eligible(task: &Task, checkout: CheckoutKind) -> bool {
    let settled = matches!(
        task.status.as_str(),
        status::APPROVED | status::STALE | "superseded"
    );
    match checkout {
        CheckoutKind::StableWriter => settled,
        CheckoutKind::LegacyWriter { generation } => {
            generation < task.input_generation
                || matches!(task.status.as_str(), status::STALE | "superseded")
        }
        CheckoutKind::ReadOnlyView { generation, round } => {
            generation < task.input_generation
                || generation == task.input_generation
                    && round.is_some_and(|round| round < task.round)
                || settled
                || matches!(task.status.as_str(), status::CANCELLED | status::SKIPPED)
        }
    }
}

#[cfg(test)]
mod tests;
