//! What becomes of the findings a fix owns, those whose newest fix it is, and
//! whether it has ended.

use super::fixes::{current_fix, span};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::prompts;
use crate::lean::tasks::status;

/// Whether the fix row `x` is the newest of its finding.
pub(super) const NEWEST: &str =
    "x.rowid=(SELECT MAX(n.rowid) FROM code_review_fixes n WHERE n.finding=x.finding)";

/// A step that the findings of a fix take at once.
#[derive(Clone, Copy)]
pub(in crate::lean) enum FixStep {
    /// Its plan starts or is resumed.
    Started,
    Cancelled,
    /// Its plan stopped with work left.
    Stopped,
    /// It ended, so its findings wait to be checked again.
    Ended,
    /// The session of its fixes is deleted.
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

/// Where a fix ended.
pub(in crate::lean) struct FixEnd {
    pub plan: String,
    /// Whether the fix has a plan that came after this one.
    pub superseded: bool,
    /// The branch and commit its completion records. A plan without final
    /// audit is never completed and records none.
    pub result: Option<(String, String)>,
}

impl Store {
    /// Takes a step with the fix the session works on. Returns the review, if
    /// the step changed a finding of it.
    pub(in crate::lean) fn advance_fix(
        &self,
        session: &str,
        step: FixStep,
    ) -> Result<Option<String>> {
        self.transaction(|tx| match current_fix(tx, session)? {
            Some(fix) => advance(tx, (session, Some(fix.started)), step),
            None => Ok(None),
        })
    }

    /// Lets the findings of a fix that ended wait to be checked again. Returns
    /// the review, if that changed one of them.
    pub(in crate::lean) fn end_fix(&self, fix: &FixId) -> Result<Option<String>> {
        let own = (fix.session.as_str(), Some(fix.started));
        self.transaction(|tx| advance(tx, own, FixStep::Ended))
    }

    /// Each fix with a finding that may still get another outcome.
    pub(in crate::lean) fn fixes_awaiting_outcome(&self) -> Result<Vec<FixId>> {
        use Outcome::{Checking, Fixing, Left, Waiting};
        let open = params![
            word(Waiting)?,
            word(Fixing)?,
            word(Checking)?,
            word(Left)?,
            prompts::FIX_CANCELLED
        ];
        query_rows(
            &self.db(),
            &format!(
                "SELECT DISTINCT x.conversation_id,x.started FROM code_review_fixes x
                 JOIN code_review_findings f ON f.id=x.finding
                 WHERE x.conversation_id IS NOT NULL AND {NEWEST}
                 AND (f.outcome IN (?1,?2,?3) OR (f.outcome=?4 AND f.outcome_note=?5))"
            ),
            open,
            FixId::from_row,
        )
    }

    /// The last completion of the session with a plan of the fix or, for a plan
    /// without final audit, its last report once all its tasks are approved. So
    /// ends an audited plan as well when the session turned to something else
    /// before it was completed.
    pub(in crate::lean) fn last_fix_end(&self, fix: &FixId) -> Result<Option<FixEnd>> {
        let db = self.db();
        let span = span(&db, fix)?;
        let found = db.query_row(
            "SELECT e.plan_id,json_extract(e.payload,'$.branch'),json_extract(e.payload,'$.commit'),
               EXISTS(SELECT 1 FROM plans n WHERE n.conversation_id=?1 AND n.created_ms<?4
                 AND (n.created_ms,n.rowid)>(p.created_ms,p.rowid))
             FROM events e JOIN plans p ON p.id=e.plan_id
             WHERE e.conversation_id=?1 AND p.created_ms>=?3 AND p.created_ms<?4
               AND (e.kind='session_completed' OR (e.kind='plan_report_published'
                 AND (json_extract(e.payload,'$.audit') IS NULL
                   OR (?5 AND (SELECT json_extract(a.payload,'$.approved') FROM events a
                     WHERE a.seq=json_extract(e.payload,'$.audit'))))
                 AND NOT EXISTS(SELECT 1 FROM tasks t WHERE t.plan_id=e.plan_id
                   AND t.status<>'superseded'
                   AND (t.status<>?2 OR json_extract(t.spec,'$.deferred')))))
             ORDER BY e.seq DESC LIMIT 1",
            params![
                fix.session,
                status::APPROVED,
                span.from_ms,
                span.until_ms,
                span.closed
            ],
            |row| {
                let branch: Option<String> = row.get(1)?;
                let commit: Option<String> = row.get(2)?;
                Ok(FixEnd {
                    plan: row.get(0)?,
                    superseded: row.get(3)?,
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
}

/// Releases what every fix in a session that is deleted holds. Returns the
/// review, unless it goes with the session.
pub(in crate::lean::store) fn release_deleted_fixes(
    tx: &Transaction<'_>,
    session: &str,
) -> Result<Option<String>> {
    let released = advance(tx, (session, None), FixStep::Deleted)?;
    let Some(review) = released else {
        return Ok(None);
    };
    let stays: bool = tx.query_row(
        "SELECT conversation_id<>?2 FROM code_reviews WHERE id=?1",
        [&review, session],
        |row| row.get(0),
    )?;
    Ok(stays.then_some(review))
}

/// A fix of a session, by the event that started it, or all of them.
type Own<'a> = (&'a str, Option<i64>);

fn advance(tx: &Transaction<'_>, own: Own<'_>, step: FixStep) -> Result<Option<String>> {
    let fixed: Option<String> = tx
        .query_row(
            "SELECT review FROM code_review_fixes WHERE conversation_id=?1 LIMIT 1",
            [own.0],
            |row| row.get(0),
        )
        .optional()?;
    let Some(review) = fixed else {
        return Ok(None);
    };
    let mut changed = take_step(tx, own, &review, step.rule())?;
    if matches!(step, FixStep::Deleted) {
        changed += list_again(tx, own.0, &review)?;
    }
    if changed == 0 {
        return Ok(None);
    }
    bump(tx, &review)?;
    Ok(Some(review))
}

/// Stamps every finding of the session with the revision [`advance`] then
/// raises the review to, so that those that keep their outcome are listed again
/// without the session. Returns how many.
fn list_again(tx: &Transaction<'_>, session: &str, review: &str) -> Result<usize> {
    let sql = format!(
        "UPDATE code_review_findings SET revision=(SELECT revision+1 FROM code_reviews WHERE id=?2)
         WHERE id IN (SELECT x.finding FROM code_review_fixes x WHERE x.conversation_id=?1 AND {NEWEST})"
    );
    Ok(tx.execute(&sql, params![session, review])?)
}

/// Moves the findings and stamps them with the revision [`advance`] then raises
/// the review to. Returns how many moved.
fn take_step(
    tx: &Transaction<'_>,
    (session, started): Own<'_>,
    review: &str,
    rule: Rule,
) -> Result<usize> {
    let from = rule.from.iter().map(word).collect::<Result<Vec<_>>>()?;
    let revived = rule.revives.then_some(prompts::FIX_CANCELLED);
    let sql = format!(
        "UPDATE code_review_findings SET outcome=?2,outcome_note=?3,outcome_note_ref=NULL,marked=0,
           revision=(SELECT revision+1 FROM code_reviews WHERE id=?4)
         WHERE id IN (SELECT x.finding FROM code_review_fixes x
             WHERE x.conversation_id=?1 AND (?8 IS NULL OR x.started=?8) AND {NEWEST})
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
        revived,
        started
    ];
    Ok(tx.execute(&sql, moved)?)
}
