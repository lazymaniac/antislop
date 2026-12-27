//! Deleting a session with everything the runtime allocated for it. Its rows
//! go last, so an interrupted deletion can be repeated.
use super::finish::FinishLease;
use super::*;
use crate::lean::paths::unfinished_rename;

mod files;
mod history;
mod resources;
use crate::lean::core::worktree::cleanup::allocations::entry_names;
use resources::Resources;

impl Core {
    /// Delete an idle session. Without `discard`, work that exists nowhere
    /// else refuses the deletion and is named. Returns the session's branch
    /// when it is kept because `main` does not contain it.
    pub fn delete_session(&self, conversation: &str, discard: bool) -> Result<Option<String>> {
        self.require_finished_rename()?;
        let lease = self.reserve_deletion(conversation)?;
        let resources = Resources::load(self, conversation)?;
        if !discard {
            let unsaved = resources.unsaved()?;
            require(
                unsaved.is_empty(),
                &format!("{}: {}", daemon::UNSAVED_WORK, unsaved.join("; ")),
            )?;
        }
        require(
            self.native.retire_conversation(conversation)?,
            "an agent of this session is still closing; delete the session again in a moment",
        )?;
        let kept = git::cancelled_by(&lease.cancel, || {
            self.release_code_review(conversation)?;
            resources.release_git(self)
        })?;
        resources.remove_files(self)?;
        if let Some(review) = self.store.delete_session(conversation)? {
            self.announce_released_findings(&review);
        }
        Ok(kept)
    }

    /// Until then the former state directory may not be recorded and old view
    /// names not registered, so their histories would be left without a trace.
    fn require_finished_rename(&self) -> Result<()> {
        require(
            unfinished_rename(&self.state)?.is_none(),
            "the rename of the project state directory is not finished; restarting antislop \
             retries it, and the session can be deleted after that",
        )
    }

    /// No work starts in a session while its resources are removed.
    fn reserve_deletion<'a>(&'a self, conversation: &'a str) -> Result<FinishLease<'a>> {
        // Keep the established plan-to-running lock order used by idle checks.
        let plans = self.activity.plans.lock().expect("plans mutex");
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        require(
            self.is_idle_with_plans(conversation, &plans),
            "stop this session's work before deleting it",
        )?;
        Ok(FinishLease::take(self, conversation))
    }
}

#[cfg(test)]
mod tests;
