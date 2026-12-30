//! The findings that wait to be checked again after a fix, and those whose
//! recheck gave no answer.

use super::outcomes::NEWEST;
use super::*;
use crate::lean::code_review::Outcome;

/// How the recheck of one finding ended.
pub(in crate::lean) enum Rechecked<'a> {
    /// The check answered.
    Answered(Outcome, &'a str),
    /// It failed or was stopped, for this reason, and may be repeated.
    Unanswered(&'a str),
}

impl Store {
    /// Stores how checking a finding again ended, unless a newer fix took the
    /// finding or it no longer waits for the check.
    pub(in crate::lean) fn conclude_recheck(
        &self,
        fix: &FixId,
        id: &str,
        end: Rechecked<'_>,
    ) -> Result<()> {
        let _content_write = self.lock_content();
        let mut db = self.db();
        let tx = db.transaction()?;
        let Some(review) = checking(&tx, fix, id)? else {
            return Ok(());
        };
        let outcome = match end {
            Rechecked::Answered(outcome, note) => (outcome, note),
            Rechecked::Unanswered(reason) => {
                record_unanswered(&tx, &fix.session, id)?;
                (Outcome::Left, reason)
            }
        };
        self.write_outcome(&tx, &review, id, outcome)?;
        tx.commit()?;
        Ok(())
    }

    /// The conversation and id of each review with a finding that waits to be
    /// checked again.
    pub(in crate::lean) fn reviews_awaiting_recheck(&self) -> Result<Vec<(String, String)>> {
        self.pairs(
            &format!(
                "SELECT DISTINCT r.conversation_id,r.id FROM code_review_fixes x
                 JOIN code_review_findings f ON f.id=x.finding
                 JOIN code_reviews r ON r.id=x.review
                 WHERE x.conversation_id IS NOT NULL AND {NEWEST} AND f.outcome=?1"
            ),
            params![word(Outcome::Checking)?],
        )
    }

    /// The findings of `review` that wait to be checked again, each after its
    /// fix, in the order of their numbers.
    pub(in crate::lean) fn waiting_rechecks(&self, review: &str) -> Result<Vec<(FixId, String)>> {
        query_rows(
            &self.db(),
            &format!(
                "SELECT x.conversation_id,x.started,x.finding FROM code_review_fixes x
                 JOIN code_review_findings f ON f.id=x.finding
                 WHERE x.review=?1 AND x.conversation_id IS NOT NULL AND {NEWEST}
                 AND f.outcome=?2 ORDER BY f.number"
            ),
            params![review, word(Outcome::Checking)?],
            |row| Ok((FixId::from_row(row)?, row.get(2)?)),
        )
    }

    /// Makes each finding whose recheck may be repeated wait for it again and
    /// says whether there was one.
    pub(in crate::lean) fn repeat_rechecks(&self, review: &str) -> Result<bool> {
        let _content_write = self.lock_content();
        let mut db = self.db();
        let tx = db.transaction()?;
        let ids = repeatable_rechecks(&tx, review)?;
        if ids.is_empty() {
            return Ok(false);
        }
        for id in ids {
            self.write_outcome(&tx, review, &id, (Outcome::Checking, ""))?;
            tx.execute("DELETE FROM code_review_unchecked WHERE finding=?1", [id])?;
        }
        tx.commit()?;
        Ok(true)
    }
}

/// The findings whose recheck gave no answer, that are not marked for another
/// fix and that no newer fix took.
pub(super) fn repeatable_rechecks(db: &Connection, review: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare(&format!(
        "SELECT f.id FROM code_review_unchecked u
         JOIN code_review_findings f ON f.id=u.finding
         JOIN code_review_fixes x ON x.finding=u.finding AND x.conversation_id=u.conversation_id
         WHERE f.review=?1 AND f.outcome=?2 AND f.marked=0 AND {NEWEST} ORDER BY f.number"
    ))?;
    let left = params![review, word(Outcome::Left)?];
    let rows = statement.query_map(left, |row| row.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// The review of the finding, while it waits for the recheck of this fix.
fn checking(tx: &Transaction<'_>, fix: &FixId, id: &str) -> Result<Option<String>> {
    let sql = format!(
        "SELECT x.review FROM code_review_fixes x
         JOIN code_review_findings f ON f.id=x.finding
         WHERE x.conversation_id=?1 AND x.started=?2 AND x.finding=?3 AND {NEWEST} AND f.outcome=?4"
    );
    let checking = params![fix.session, fix.started, id, word(Outcome::Checking)?];
    let review = tx.query_row(&sql, checking, |row| row.get(0));
    Ok(review.optional()?)
}

fn record_unanswered(tx: &Transaction<'_>, session: &str, id: &str) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO code_review_unchecked(finding,conversation_id) VALUES(?1,?2)",
        params![id, session],
    )?;
    Ok(())
}
