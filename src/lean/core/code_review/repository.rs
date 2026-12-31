//! The one place that says which repository holds the snapshot of a session's
//! review: the project's own, or, for a project in no Git repository, a private
//! one. Pins, checkouts, sizes, commands and agents then use either alike.

use crate::lean::code_review::{
    Offered, Pending, Private, Resolved, Scope, Suggestions, pending, resolve, suggest,
};
use crate::lean::*;

const NO_GIT: &str = "the project has no Git repository";

impl Core {
    /// Resolves what a review of this session would cover. Nothing in the
    /// project changes.
    pub fn resolve_review_scope(&self, conversation: &str, scope: &Scope) -> Result<Resolved> {
        let refused = scope
            .is_change()
            .then(|| format!("review scope {scope}: {NO_GIT}"));
        self.in_scope_repository(conversation, refused, |repository| {
            resolve(repository, scope)
        })
    }

    /// What a scope can be chosen from in the project of this session.
    pub fn suggest_review_scopes(
        &self,
        conversation: &str,
        offered: Offered,
    ) -> Result<Suggestions> {
        let refused = offered.is_history().then(|| NO_GIT.to_owned());
        self.in_scope_repository(conversation, refused, |repository| {
            suggest(repository, offered)
        })
    }

    /// Reads the project's own repository, or the session's private one unless
    /// `refused` says that this cannot be answered without Git.
    fn in_scope_repository<T>(
        &self,
        conversation: &str,
        refused: Option<String>,
        read: impl FnOnce(&Path) -> Result<T>,
    ) -> Result<T> {
        let project = self.code_review_project(conversation)?;
        if git::is_repository(&project) {
            return read(&project);
        }
        // A repository that Git cannot read is an error, not a missing one.
        paths::project_identity(&project)?;
        if let Some(reason) = refused {
            return Err(Error::Invalid(reason));
        }
        let private = Private::of(&self.state, conversation);
        let lock = self.locks.turn(conversation, "review-repository");
        let _one = lock.lock().expect("review repository mutex");
        private.create(&project)?;
        read(private.path())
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
