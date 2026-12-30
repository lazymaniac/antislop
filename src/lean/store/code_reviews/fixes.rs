//! The fixes of a review's findings. A fix runs in a session, today that of the
//! review, which can hold several fixes, one after another.

use super::outcomes::NEWEST;
use super::*;
use crate::lean::code_review::{FixScope, Outcome, PREVIEW_AGAIN};
use crate::lean::prompts;
use crate::lean::store::TeamOrigin;
use crate::lean::store::workflow::begin_planning;
use crate::lean::tasks::Team;
use serde_json::json;

/// A fix to start in the session of its review.
pub(in crate::lean) struct NewFix<'a> {
    pub review: &'a str,
    pub conversation: &'a str,
    pub team: Team,
    /// The ids of the findings it takes, each of them marked.
    pub findings: &'a [&'a str],
    pub scope: &'a FixScope,
    /// The commit the fix starts from.
    pub base: &'a str,
}

/// One fix: the session it runs in and the event that started it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::lean) struct FixId {
    pub session: String,
    pub started: i64,
}

impl FixId {
    pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            session: row.get(0)?,
            started: row.get(1)?,
        })
    }
}

/// The plans of a fix: those made from `from_ms` on and before `until_ms`.
pub(super) struct Span {
    pub from_ms: i64,
    pub until_ms: i64,
    /// Whether the session has turned to something else since.
    pub closed: bool,
}

/// What ends a fix: the session starts another or asks about a new goal.
const NEXT_GOAL: &str = "(kind='code_review_fix_started'
     OR (kind='workflow' AND json_extract(payload,'$.phase')='interview'))";

impl Store {
    /// Makes the fix what its session plans next and hands it its findings,
    /// which lose their mark.
    pub(in crate::lean) fn begin_fix(&self, fix: &NewFix<'_>) -> Result<()> {
        let _content_write = self.lock_content();
        let request = self.content.encode(&fix.scope.request)?;
        self.transaction(|tx| {
            begin_planning(tx, fix.conversation, &fix.scope.summary, &request)?;
            let started = record_start(tx, fix)?;
            let team = fix.team.name();
            let reason = format!(prompts::template!(FIX_RIGOR_REASON), team = team);
            Self::save_team_tx(tx, fix.conversation, fix.team, &reason, TeamOrigin::User)?;
            take_findings(tx, fix, started)
        })
    }

    /// The numbers of the findings the session fixes now; none once it has
    /// turned to something else, and none for any other session.
    pub(in crate::lean) fn fixed_finding_numbers(&self, conversation: &str) -> Result<Vec<u32>> {
        let db = self.db();
        let Some(fix) = current_fix(&db, conversation)? else {
            return Ok(Vec::new());
        };
        query_column(
            &db,
            "SELECT f.number FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id=?1 AND x.started=?2 ORDER BY f.number",
            params![conversation, fix.started],
        )
    }

    /// Whether a fix of this session has findings without a final outcome.
    pub(in crate::lean) fn fix_open(&self, conversation: &str) -> Result<bool> {
        use Outcome::{Checking, Fixing, Waiting};
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id=?1 AND {NEWEST} AND f.outcome IN (?2,?3,?4))"
        );
        let open = params![conversation, word(Waiting)?, word(Fixing)?, word(Checking)?];
        Ok(self.db().query_row(&sql, open, |row| row.get(0))?)
    }

    /// Whether a fix is what the session works on, or worked on last.
    pub(in crate::lean) fn has_current_fix(&self, conversation: &str) -> Result<bool> {
        Ok(current_fix(&self.db(), conversation)?.is_some())
    }

    /// Whether `plan` belongs to the fix the session works on.
    pub(in crate::lean) fn is_fix_plan(&self, conversation: &str, plan: &str) -> Result<bool> {
        let db = self.db();
        if current_fix(&db, conversation)?.is_none() {
            return Ok(false);
        }
        let made = params![plan, fix_started_ms(&db, conversation)?];
        let sql = "SELECT EXISTS(SELECT 1 FROM plans WHERE id=?1 AND created_ms>=?2)";
        Ok(db.query_row(sql, made, |row| row.get(0))?)
    }

    /// Whether the session works on a fix that has no plan yet.
    pub(in crate::lean) fn fix_awaits_plan(&self, conversation: &str) -> Result<bool> {
        let db = self.db();
        if current_fix(&db, conversation)?.is_none() {
            return Ok(false);
        }
        let made = params![conversation, fix_started_ms(&db, conversation)?];
        let sql = "SELECT NOT EXISTS(SELECT 1 FROM plans
             WHERE conversation_id=?1 AND created_ms>=?2)";
        Ok(db.query_row(sql, made, |row| row.get(0))?)
    }

    /// The commit a fix started from.
    pub(in crate::lean) fn fix_base(&self, fix: &FixId) -> Result<String> {
        let base = self.db().query_row(
            "SELECT json_extract(payload,'$.base') FROM events WHERE seq=?1",
            [fix.started],
            |row| row.get(0),
        );
        let missing = || Error::Invalid("the fix records no commit it started from".into());
        base.optional()?.ok_or_else(missing)
    }
}

/// The newest fix of a session, while the session has not turned to something
/// else since.
pub(super) fn current_fix(db: &Connection, session: &str) -> Result<Option<FixId>> {
    let started: Option<i64> = db.query_row(
        "SELECT MAX(started) FROM code_review_fixes WHERE conversation_id=?1",
        [session],
        |row| row.get(0),
    )?;
    let fix = started.map(|started| FixId {
        session: session.to_owned(),
        started,
    });
    let Some(fix) = fix else {
        return Ok(None);
    };
    Ok((!span(db, &fix)?.closed).then_some(fix))
}

/// When the fix a session works on started, else 0. Work from before it is not
/// the fix's to take over.
pub(in crate::lean) fn fix_started_ms(db: &Connection, session: &str) -> Result<i64> {
    let fix = current_fix(db, session)?;
    fix.map_or(Ok(0), |fix| Ok(span(db, &fix)?.from_ms))
}

pub(super) fn span(db: &Connection, fix: &FixId) -> Result<Span> {
    let from_ms = db.query_row(
        "SELECT created_ms FROM events WHERE seq=?1",
        [fix.started],
        |row| row.get(0),
    )?;
    let sql = format!(
        "SELECT created_ms FROM events
         WHERE conversation_id=?1 AND seq>?2 AND {NEXT_GOAL} ORDER BY seq LIMIT 1"
    );
    let next: Option<i64> = db
        .query_row(&sql, params![fix.session, fix.started], |row| row.get(0))
        .optional()?;
    Ok(Span {
        from_ms,
        until_ms: next.unwrap_or(i64::MAX),
        closed: next.is_some(),
    })
}

/// A finding unmarked since the preview refuses the whole fix.
fn take_findings(tx: &Transaction<'_>, fix: &NewFix<'_>, started: i64) -> Result<()> {
    let revision = bump(tx, fix.review)?;
    let waiting = word(Outcome::Waiting)?;
    for finding in fix.findings {
        let taken = tx.execute(
            "UPDATE code_review_findings
             SET marked=0,outcome=?3,outcome_note='',outcome_note_ref=NULL,revision=?4
             WHERE review=?1 AND id=?2 AND marked=1",
            params![fix.review, finding, waiting, revision],
        )?;
        require(taken == 1, PREVIEW_AGAIN)?;
        tx.execute(
            "INSERT INTO code_review_fixes(review,finding,conversation_id,created_ms,started)
             VALUES(?1,?2,?3,?4,?5)",
            params![fix.review, finding, fix.conversation, now_ms(), started],
        )?;
        // It says that the recheck of an earlier fix gave no answer.
        tx.execute(
            "DELETE FROM code_review_unchecked WHERE finding=?1",
            [finding],
        )?;
    }
    Ok(())
}

/// Returns the event that tells this fix from others of its session. Its commit
/// tells later whether a finding's file was gone before the fix.
fn record_start(tx: &Transaction<'_>, fix: &NewFix<'_>) -> Result<i64> {
    let payload = json!({"review": fix.review, "base": fix.base});
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms)
         VALUES(?1,'code_review_fix_started',?2,?3)",
        params![fix.conversation, payload.to_string(), now_ms()],
    )?;
    Ok(tx.last_insert_rowid())
}
