//! The one place that says which repository holds the snapshot of a session's
//! review: the project's own, or, for a project in no Git repository, a private
//! one. Pins, checkouts, sizes, commands and agents then use either alike.

use crate::lean::code_review::{Pending, Private, Resolved, Scope, pending, resolve};
use crate::lean::*;

const NO_GIT: &str = "the project has no Git repository";

impl Core {
    /// Resolves what a review of this session would cover. Nothing in the
    /// project changes.
    pub fn resolve_review_scope(&self, conversation: &str, scope: &Scope) -> Result<Resolved> {
        let project = self.code_review_project(conversation)?;
        if git::is_repository(&project) {
            return resolve(&project, scope);
        }
        // A repository that Git cannot read is an error, not a missing one.
        paths::project_identity(&project)?;
        require(
            !scope.is_change(),
            &format!("review scope {scope}: {NO_GIT}"),
        )?;
        let private = Private::of(&self.state, conversation);
        let lock = self.locks.turn(conversation, "review-repository");
        let _one = lock.lock().expect("review repository mutex");
        private.create(&project)?;
        resolve(private.path(), scope)
    }

    /// What of the resolved scope is not committed; `None` without Git, where
    /// there is no history of the user's to compare with.
    pub(in crate::lean) fn pending_review_changes(
        &self,
        conversation: &str,
        scope: &Scope,
        resolved: &Resolved,
    ) -> Result<Option<Pending>> {
        let repository = self.snapshot_repository(conversation, &resolved.commit)?;
        if repository == Private::of(&self.state, conversation).path() {
            return Ok(None);
        }
        pending(&repository, scope, resolved)
    }

    /// The repository that holds `commit`, the snapshot of a review of this
    /// session. A later `git init` leaves it where it was made.
    pub(in crate::lean) fn snapshot_repository(
        &self,
        conversation: &str,
        commit: &str,
    ) -> Result<PathBuf> {
        let project = self.code_review_project(conversation)?;
        let private = Private::of(&self.state, conversation);
        let holds = private.exists() && (private.holds(commit) || !git::is_repository(&project));
        Ok(match holds {
            true => private.path().to_owned(),
            false => project,
        })
    }
}
