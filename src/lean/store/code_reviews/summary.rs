//! What the screen reads of a review besides its rows: its id and counts.

use super::*;
use std::collections::BTreeMap;

/// How many findings each check has in each state.
pub type FindingCounts = BTreeMap<String, BTreeMap<String, u64>>;

impl Store {
    /// The id of the review a session holds, without reading the review.
    pub fn code_review_id(&self, conversation: &str) -> Result<Option<String>> {
        let id = self.db().query_row(
            "SELECT id FROM code_reviews WHERE conversation_id=?1",
            [conversation],
            |row| row.get(0),
        );
        Ok(id.optional()?)
    }

    /// A fixed finding counts as `fixed` and no more by its state.
    pub fn code_review_finding_counts(&self, review: &str) -> Result<FindingCounts> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT check_id,IIF(outcome='fixed',outcome,state),COUNT(*)
             FROM code_review_findings WHERE review=?1 GROUP BY 1,2",
        )?;
        let rows = statement.query_map([review], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)?))
        })?;
        let mut counts = FindingCounts::new();
        for row in rows {
            let (check, state, count) = row?;
            counts.entry(check).or_default().insert(state, count as u64);
        }
        Ok(counts)
    }

    /// How many findings of the review are marked, whatever their state.
    pub fn code_review_marked_count(&self, review: &str) -> Result<u64> {
        let count = self.db().query_row(
            "SELECT COUNT(*) FROM code_review_findings WHERE review=?1 AND marked=1",
            [review],
            |row| row.get::<_, i64>(0),
        )?;
        Ok(count as u64)
    }

    /// How many files the review skipped and how many of them are unreadable.
    pub fn code_review_skipped_counts(&self, review: &str) -> Result<(u64, u64)> {
        let counts = self.db().query_row(
            "SELECT COUNT(*),COALESCE(SUM(unreadable),0) FROM code_review_skipped WHERE review=?1",
            [review],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?;
        Ok((counts.0 as u64, counts.1 as u64))
    }
}
