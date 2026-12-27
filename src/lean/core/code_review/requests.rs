//! What the review screen asks of a review besides starting and stopping it.

use super::job::announce_progress;
use super::missing_work;
use crate::lean::store::CodeReview;
use crate::lean::*;

impl Core {
    /// How many parts and rechecks continuing this review would run.
    pub fn missing_review_work(&self, review: &CodeReview) -> usize {
        let missing = missing_work(review);
        missing.parts.len() + missing.rechecks.len()
    }

    /// Marks or unmarks findings and tells the other frontends to read again.
    pub fn mark_review_findings(&self, review: &str, ids: &[String], marked: bool) -> Result<()> {
        self.store.mark_code_review_findings(review, ids, marked)?;
        announce_progress(self, review)
    }
}
