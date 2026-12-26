//! Leases and pins that keep cleanup away from checkouts in use.
use crate::lean::core::worktree::paths::worktree_path;
use crate::lean::*;
use std::collections::HashSet;
use std::time::Duration;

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
        paths: &HashSet<PathBuf>,
        cancel: &AtomicBool,
    ) -> bool {
        let mut leases = self.worktrees.leases.lock().expect("worktree leases mutex");
        while paths.iter().all(|path| leases.contains_key(path)) && !cancel.load(Ordering::SeqCst) {
            leases = self
                .worktrees
                .lease_changed
                .wait_timeout(leases, Duration::from_millis(100))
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
                .map(|owner| worktree_path(&self.state, &owner))
                .transpose()?
        } else if contract.change_kind.has_delivery() {
            Some(worktree_path(&self.state, task)?)
        } else {
            None
        };
        Ok(path)
    }
}
