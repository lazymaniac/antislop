//! The sessions that fix findings of a review.

use super::*;
use crate::lean::code_review::{FixScope, Outcome, PREVIEW_AGAIN};
use crate::lean::prompts;
use crate::lean::store::TeamOrigin;
use crate::lean::store::setup_and_conversations::insert_conversation;
use crate::lean::store::workflow::begin_planning;
use crate::lean::tasks::Team;
use serde_json::json;

/// A fix to start in a session of its own.
pub(in crate::lean) struct NewFix<'a> {
    pub review: &'a str,
    pub project: &'a str,
    pub team: Team,
    /// The ids of the findings it takes, each of them marked.
    pub findings: &'a [&'a str],
    pub scope: &'a FixScope,
    /// The commit of `main` the fix starts from.
    pub base: &'a str,
}

impl Store {
    /// Creates the session of a fix in planning and hands it its findings,
    /// which lose their mark. Returns the session.
    pub(in crate::lean) fn begin_fix_session(&self, fix: &NewFix<'_>) -> Result<String> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let request = self.content.encode(&fix.scope.request)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let conversation = insert_conversation(&tx, fix.project)?.id;
        begin_planning(&tx, &conversation, &fix.scope.summary, &request)?;
        let team = fix.team.name();
        let reason = format!(prompts::template!(FIX_RIGOR_REASON), team = team);
        Self::save_team_tx(&tx, &conversation, fix.team, &reason, TeamOrigin::User)?;
        take_findings(&tx, fix, &conversation)?;
        record_base(&tx, fix, &conversation)?;
        tx.commit()?;
        Ok(conversation)
    }

    /// The numbers of the findings this session fixes; none for any other.
    pub(in crate::lean) fn fixed_finding_numbers(&self, conversation: &str) -> Result<Vec<u32>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT f.number FROM code_review_fixes x
             JOIN code_review_findings f ON f.id=x.finding
             WHERE x.conversation_id=?1 ORDER BY f.number",
        )?;
        let rows = statement.query_map([conversation], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

/// A finding unmarked since the preview refuses the whole fix.
fn take_findings(tx: &Transaction<'_>, fix: &NewFix<'_>, conversation: &str) -> Result<()> {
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
            "INSERT INTO code_review_fixes(review,finding,conversation_id,created_ms)
             VALUES(?1,?2,?3,?4)",
            params![fix.review, finding, conversation, now_ms()],
        )?;
    }
    Ok(())
}

/// Kept to tell later whether a finding's file was gone before the fix.
fn record_base(tx: &Transaction<'_>, fix: &NewFix<'_>, conversation: &str) -> Result<()> {
    let payload = json!({"review": fix.review, "base": fix.base});
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms)
         VALUES(?1,'code_review_fix_started',?2,?3)",
        params![conversation, payload.to_string(), now_ms()],
    )?;
    Ok(())
}
