//! What becomes of the findings a fix session owns, those whose newest fix
//! names it, and whether that session has ended.

use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::prompts;
use crate::lean::tasks::status;

/// Whether the fix row `x` is the newest of its finding.
const NEWEST: &str =
    "x.rowid=(SELECT MAX(n.rowid) FROM code_review_fixes n WHERE n.finding=x.finding)";

/// A step that the findings of a fix session take at once.
#[derive(Clone, Copy)]
pub(in crate::lean) enum FixStep {
    /// Its plan starts or is resumed.
    Started,
    Cancelled,
    /// Its plan stopped with work left.
    Stopped,
    /// It ended, so its findings wait to be checked again.
    Ended,
    Deleted,
}

/// Which findings a step takes, and where to.
struct Rule {
    from: &'static [Outcome],
    /// Whether a finding that a cancellation released comes back.
    revives: bool,
    to: Outcome,
    note: &'static str,
}

impl FixStep {
    fn rule(self) -> Rule {
        use Outcome::{Checking, Fixing, Left, Waiting};
        let rule = |from, revives, to, note| Rule {
            from,
            revives,
            to,
            note,
        };
        let open: &[Outcome] = &[Waiting, Fixing];
        match self {
            Self::Started => rule(open, true, Fixing, ""),
            Self::Cancelled => rule(open, false, Left, prompts::FIX_CANCELLED),
            Self::Stopped => rule(&[Fixing], false, Fixing, prompts::FIX_STOPPED),
            Self::Ended => rule(open, true, Checking, ""),
            Self::Deleted => rule(
                &[Waiting, Fixing, Checking],
                false,
                Left,
                prompts::FIX_DELETED,
            ),
        }
    }
}

/// Where a fix session ended.
pub(in crate::lean) struct FixEnd {
    pub plan: String,
    /// The branch and commit its completion records. A plan without final
    /// audit is never completed and records none.
    pub result: Option<(String, String)>,
}

impl Store {
    /// Returns the review, if the step changed a finding of it.
    pub(in crate::lean) fn advance_fix(
        &self,
        session: &str,
        step: FixStep,
    ) -> Result<Option<String>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let changed = advance_fix_in(&tx, session, step)?;
        tx.commit()?;
        Ok(changed)
    }

    /// Stores what checking a finding again showed, unless a newer fix took
    /// the finding or it no longer waits for the check.
    pub(in crate::lean) fn conclude_recheck(
        &self,
        session: &str,
        id: &str,
        outcome: (Outcome, &str),
    ) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        let sql = format!(
            "SELECT x.review FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id=?1 AND x.finding=?2 AND {NEWEST} AND f.outcome=?3"
        );
        let checking = params![session, id, word(Outcome::Checking)?];
        let review: Option<String> = tx.query_row(&sql, checking, |row| row.get(0)).optional()?;
        if let Some(review) = review {
            self.write_outcome(&tx, &review, id, outcome)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Each fix session with a finding that may still get another outcome,
    /// with the review of that finding.
    pub(in crate::lean) fn fixes_awaiting_outcome(&self) -> Result<Vec<(String, String)>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT DISTINCT x.conversation_id,x.review FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id IS NOT NULL AND {NEWEST}
             AND (f.outcome IN (?1,?2,?3) OR (f.outcome=?4 AND f.outcome_note=?5))"
        ))?;
        use Outcome::{Checking, Fixing, Left, Waiting};
        let open = params![
            word(Waiting)?,
            word(Fixing)?,
            word(Checking)?,
            word(Left)?,
            prompts::FIX_CANCELLED
        ];
        let rows = statement.query_map(open, |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The findings of a fix session that wait to be checked again.
    pub(in crate::lean) fn awaiting_recheck(&self, session: &str) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT x.finding FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id=?1 AND {NEWEST} AND f.outcome=?2 ORDER BY f.number"
        ))?;
        let checking = params![session, word(Outcome::Checking)?];
        let rows = statement.query_map(checking, |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The last completion of a session or, for a plan without final audit,
    /// the last report of a plan whose tasks are all approved.
    pub(in crate::lean) fn last_fix_end(&self, session: &str) -> Result<Option<FixEnd>> {
        let found = self.db().query_row(
            "SELECT e.plan_id,json_extract(e.payload,'$.branch'),json_extract(e.payload,'$.commit')
             FROM events e WHERE e.conversation_id=?1 AND (e.kind='session_completed'
               OR (e.kind='plan_report_published' AND json_extract(e.payload,'$.audit') IS NULL
                 AND NOT EXISTS(SELECT 1 FROM tasks t WHERE t.plan_id=e.plan_id
                   AND t.status<>'superseded'
                   AND (t.status<>?2 OR json_extract(t.spec,'$.deferred')))))
             ORDER BY e.seq DESC LIMIT 1",
            params![session, status::APPROVED],
            |row| {
                let branch: Option<String> = row.get(1)?;
                let commit: Option<String> = row.get(2)?;
                Ok(FixEnd {
                    plan: row.get(0)?,
                    result: branch.zip(commit),
                })
            },
        );
        Ok(found.optional()?)
    }

    /// Whether the last report of a plan says it reached its goal: it takes
    /// no final audit, or the audit approved it.
    pub(in crate::lean) fn plan_reached_goal(&self, plan: &str) -> Result<bool> {
        let passed = self.db().query_row(
            "SELECT json_extract(r.payload,'$.audit') IS NULL
               OR IFNULL(json_extract(a.payload,'$.approved'),0)
             FROM events r LEFT JOIN events a ON a.seq=json_extract(r.payload,'$.audit')
             WHERE r.plan_id=?1 AND r.kind='plan_report_published' ORDER BY r.seq DESC LIMIT 1",
            [plan],
            |row| row.get(0),
        );
        Ok(passed.optional()?.unwrap_or(false))
    }

    /// The commit the fix of this session started from.
    pub(in crate::lean) fn fix_base(&self, session: &str) -> Result<String> {
        let base = self.db().query_row(
            "SELECT json_extract(payload,'$.base') FROM events
             WHERE conversation_id=?1 AND kind='code_review_fix_started'",
            [session],
            |row| row.get(0),
        );
        let missing = || Error::Invalid("the fix session records no commit it started from".into());
        base.optional()?.ok_or_else(missing)
    }
}

/// [`Store::advance_fix`] as part of a larger change.
pub(in crate::lean::store) fn advance_fix_in(
    tx: &Transaction<'_>,
    session: &str,
    step: FixStep,
) -> Result<Option<String>> {
    let fixed: Option<String> = tx
        .query_row(
            "SELECT review FROM code_review_fixes WHERE conversation_id=?1 LIMIT 1",
            [session],
            |row| row.get(0),
        )
        .optional()?;
    let Some(review) = fixed else {
        return Ok(None);
    };
    if take_step(tx, (session, &review), step.rule())? == 0 {
        return Ok(None);
    }
    bump(tx, &review)?;
    Ok(Some(review))
}

/// Moves the findings and stamps them with the revision [`advance_fix_in`] then
/// raises the review to. Returns how many moved.
fn take_step(tx: &Transaction<'_>, (session, review): (&str, &str), rule: Rule) -> Result<usize> {
    let from = rule.from.iter().map(word).collect::<Result<Vec<_>>>()?;
    let revived = rule.revives.then_some(prompts::FIX_CANCELLED);
    let sql = format!(
        "UPDATE code_review_findings SET outcome=?2,outcome_note=?3,outcome_note_ref=NULL,marked=0,
           revision=(SELECT revision+1 FROM code_reviews WHERE id=?4)
         WHERE id IN (SELECT x.finding FROM code_review_fixes x WHERE x.conversation_id=?1 AND {NEWEST})
           AND (outcome IN (SELECT value FROM json_each(?5)) OR (outcome=?6 AND outcome_note=?7))
           AND (outcome<>?2 OR outcome_note<>?3)"
    );
    let moved = params![
        session,
        word(rule.to)?,
        rule.note,
        review,
        serde_json::to_string(&from)?,
        word(Outcome::Left)?,
        revived
    ];
    Ok(tx.execute(&sql, moved)?)
}
