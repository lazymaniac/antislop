//! Finds what sessions deleted by older versions left behind. It is only
//! reported: it can hold work that exists nowhere else.
use crate::lean::core::task::runtime::owner_directory;
use crate::lean::core::worktree::cleanup::allocations::{allocations, entry_names};
use crate::lean::*;
use std::collections::BTreeSet;

impl Core {
    /// Logs every leftover and keeps a one-line summary for the frontends.
    pub(in crate::lean::core) fn report_leftovers(&self) -> Result<()> {
        let found = self.leftovers()?;
        if found.is_empty() {
            return Ok(());
        }
        for path in &found {
            eprintln!("antislop: left by a deleted session: {}", path.display());
        }
        let _ = self.worktrees.leftovers.set(format!(
            "{} directories of deleted sessions are still in {}; daemon.log there lists them",
            found.len(),
            self.state.display()
        ));
        Ok(())
    }

    fn leftovers(&self) -> Result<Vec<PathBuf>> {
        let tasks = self.store.tasks_of_conversation(None)?;
        let owned = allocations(&self.store, &self.state, None, &tasks)?;
        let worktrees = self.state.join("worktrees");
        let files = self.state.join("task-state");
        let checkouts = entry_names(&worktrees)?
            .into_iter()
            .map(|name| worktrees.join(name))
            .filter(|path| !self.store.repair_pending(path))
            .filter(|path| !owned.iter().any(|allocation| allocation.path == *path));
        let mut used = BTreeSet::new();
        for task in &tasks {
            used.extend(owner_directory(&self.store, &self.state, task)?);
        }
        let states = entry_names(&files)?
            .into_iter()
            .map(|name| files.join(name))
            .filter(|path| !used.contains(path));
        Ok(checkouts.chain(states).collect())
    }
}
