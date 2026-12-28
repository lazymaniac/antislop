//! What the screen reads of a review besides its rows: its id and counts.

use super::*;
use crate::lean::code_review::FindingState;
use std::collections::BTreeMap;

/// How many findings each check has in each state.
pub type FindingCounts = BTreeMap<String, BTreeMap<String, u64>>;

/// Where a finding that makes its check fail was reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailingPlace {
    pub check: String,
    pub part: u32,
    pub path: Option<String>,
    /// A fix removed it; the check stays failed.
    pub fixed: bool,
}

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

    /// A fixed finding counts as `fixed` and no more by its state, and one that
    /// stands behind another is fixed with it.
    pub fn code_review_finding_counts(&self, review: &str) -> Result<FindingCounts> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT f.check_id,IIF(COALESCE(k.outcome,f.outcome)='fixed','fixed',f.state),COUNT(*)
             FROM code_review_findings f LEFT JOIN code_review_findings k ON k.id=f.same_as
             WHERE f.review=?1 GROUP BY 1,2",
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

    /// The findings that stand against a check: in the scope or outside it,
    /// also when another check reports the same defect or nobody could test it.
    /// Notes, candidates and rejected ones fail no check.
    pub fn code_review_failing_places(&self, review: &str) -> Result<Vec<FailingPlace>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT f.check_id,f.part,f.path,COALESCE(k.outcome,f.outcome) IS 'fixed'
             FROM code_review_findings f LEFT JOIN code_review_findings k ON k.id=f.same_as
             WHERE f.review=?1 AND f.state IN (?2,?3,?4,?5)",
        )?;
        let states = params![
            review,
            word(FindingState::Open)?,
            word(FindingState::Outside)?,
            word(FindingState::NotChecked)?,
            word(FindingState::Repeated)?
        ];
        let rows = statement.query_map(states, |row| {
            Ok(FailingPlace {
                check: row.get(0)?,
                part: row.get(1)?,
                path: row.get(2)?,
                fixed: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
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
