//! Task-owned cleanup after execution and revisions; busy views are retried.
use crate::lean::core::task::runtime;
#[cfg(test)]
use crate::lean::core::worktree::paths::task_view_paths;
use crate::lean::core::worktree::paths::{is_foreign_checkout, release_view, task_path_component};
use crate::lean::store::runtime_names::CheckoutIdentity;
use crate::lean::*;

pub(in crate::lean::core) mod allocations;
mod lease;
mod session;
pub(in crate::lean) use lease::{WorktreeLease, WorktreeLeaseState};

impl Core {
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
        git::cancelled_by(&self.activity.stopping, || {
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
        });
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
                    let branch = format!("antislop/{name}");
                    let outputs = self.store.artifact_output_history(&task)?;
                    git::remove_clean_writer(&project, &path, &branch, &outputs)?;
                    let conversation = self.store.plan_conversation(&task.plan_id)?;
                    git::delete_released_branch(&project, &conversation, &branch)?;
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
        // Last, so that a failure here never keeps a checkout.
        if let Err(error) = self.sweep_approved_task(id) {
            first_error.get_or_insert(error);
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

    fn sweep_approved_task(&self, id: &str) -> Result<()> {
        let (task, settled) = {
            let _graph = self.locks.graph();
            if self.activity.task_running(id) {
                return Ok(());
            }
            // What a run that starts after this writes is not the settled one's.
            (self.store.task_by_id(id)?, std::time::SystemTime::now())
        };
        let Some(task) = task else {
            return Ok(());
        };
        let sweep = runtime::sweep_approved(self, &task, settled)?;
        let name = task.spec["id"].as_str().unwrap_or(&task.id);
        if let Some(text) = sweep.removal_text(name, "its approval") {
            self.notice(&self.store.plan_conversation(&task.plan_id)?, &text);
        }
        Ok(())
    }

    /// A task approved by an older version, or just before the daemon stopped,
    /// was not swept after its last round.
    pub(in crate::lean::core) fn sweep_approved_tasks(&self) {
        let tasks = match self.store.tasks_of_conversation(None) {
            Ok(tasks) => tasks,
            Err(error) => {
                eprintln!("antislop: files of approved tasks were not removed: {error}");
                return;
            }
        };
        for task in tasks.iter().filter(|task| task.status == status::APPROVED) {
            if self.activity.stopping.load(Ordering::SeqCst) {
                return;
            }
            if let Err(error) = self.sweep_approved_task(&task.id) {
                let id = &task.id;
                eprintln!("antislop: files of approved task {id} were not removed: {error}");
            }
        }
    }

    fn cleanup_notice(&self, id: &str, error: &Error) {
        // A stopping daemon is no failure: the next start cleans up what is left.
        if matches!(error, Error::Cancelled) {
            return;
        }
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
    let identity = store.checkout_identity(name)?;
    Ok(identity.and_then(|identity| checkout_kind(&identity, task)))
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
