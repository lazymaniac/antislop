//! The offer, made once per repository, to review the whole project.

use crate::lean::code_review::{ProjectSize, tally_whole_project};
use crate::lean::*;

impl Core {
    /// Stores the user's answer to the offer of `conversation`; it starts
    /// neither a review nor an agent.
    pub fn answer_review_offer(&self, conversation: &str, accept: bool) -> Result<()> {
        self.store.answer_review_offer(conversation, accept)
    }

    /// What a new conversation of `project` can be offered to have reviewed.
    /// A project that cannot be counted gets no offer and still starts.
    pub(in crate::lean) fn review_offer_size(
        &self,
        project: &Path,
        identity: &str,
    ) -> Option<ProjectSize> {
        let counted = self.store.review_offer_possible(identity);
        let counted = counted.and_then(|possible| match possible {
            true => tally_whole_project(project),
            false => Ok(None),
        });
        let report = |error: &Error| {
            eprintln!("antislop: review offer of {}: {error}", project.display());
        };
        counted.inspect_err(report).ok().flatten()
    }
}
