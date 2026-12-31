//! The review an orchestrator starts because the user asked for one in the
//! conversation.

use crate::lean::code_review::{Choices, PAUSED, Scope, another_session_can};
use crate::lean::*;

/// A review that was started, and the session that holds it.
pub(in crate::lean) struct AskedReview {
    pub review: String,
    pub conversation: String,
}

impl Core {
    /// Starts a review of `scope` in `conversation`, or in a new session of the
    /// same project while that one holds another review.
    pub(in crate::lean) fn start_asked_review(
        self: &Arc<Self>,
        conversation: &str,
        scope: &Scope,
        choices: Choices,
    ) -> Result<AskedReview> {
        // A paused session starts nothing, elsewhere neither.
        require(!self.store.paused(conversation)?, PAUSED)?;
        match self.resolve_and_start(conversation, scope, choices) {
            Err(Error::Invalid(reason)) if another_session_can(&reason) => {}
            started => return started,
        }
        let project = self.code_review_project(conversation)?;
        let other = self.start(&project)?.id;
        let started = self.resolve_and_start(&other, scope, choices);
        if started.is_err()
            && let Err(error) = self.delete_session(&other, false)
        {
            // An empty session that stays is harmless; why no review started
            // is what the agent has to read.
            self.show_review_failure(conversation, &error);
        }
        started
    }

    fn resolve_and_start(
        self: &Arc<Self>,
        conversation: &str,
        scope: &Scope,
        choices: Choices,
    ) -> Result<AskedReview> {
        let resolved = self.resolve_review_scope(conversation, scope)?;
        let review = self.start_code_review(conversation, scope, &resolved, choices)?;
        Ok(AskedReview {
            review,
            conversation: conversation.to_owned(),
        })
    }
}
