//! The one offer per repository to review the whole project, and its answer.

use super::*;
use crate::lean::code_review::ProjectSize;
use crate::lean::paths;
use crate::lean::store::mail_and_events::INSERT_EVENT;
use crate::lean::store::setup_and_conversations::insert_conversation;
use crate::lean::store::workflow::begin_interview;
use serde_json::json;

/// An offer's events belong to no turn and no plan.
const NO_ID: Option<&str> = None;

/// What to record for a repository that has no decision yet.
enum Offer {
    Open(ProjectSize),
    Never,
}

impl Store {
    /// Whether a conversation of the repository `identity` that starts now
    /// could be offered a review.
    pub(in crate::lean) fn review_offer_possible(&self, identity: &str) -> Result<bool> {
        let db = self.db();
        Ok(!decided(&db, identity)? && !has_conversation(&db, identity)?)
    }

    /// Creates a conversation the user starts and, with it, decides whether its
    /// repository is offered a review of `size`.
    pub(in crate::lean) fn start_conversation(
        &self,
        project: &str,
        identity: &str,
        size: Option<ProjectSize>,
    ) -> Result<Conversation> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let offer = offer_for(&tx, identity, size)?;
        let conversation = insert_conversation(&tx, project)?;
        begin_interview(&tx, &conversation.id)?;
        if let Some(offer) = offer {
            record_offer(&tx, identity, &conversation.id, offer)?;
        }
        tx.commit()?;
        Ok(conversation)
    }

    /// The same answer again changes nothing; another one is refused.
    pub(in crate::lean) fn answer_review_offer(
        &self,
        conversation: &str,
        accept: bool,
    ) -> Result<()> {
        let answer = if accept { "accepted" } else { "declined" };
        let mut db = self.db();
        let tx = db.transaction()?;
        let state = offer_state(&tx, conversation)?;
        if state == answer {
            return Ok(());
        }
        require(state == "open", "the review offer was already answered")?;
        tx.execute(
            "UPDATE review_offers SET state=?2,updated_ms=?3 WHERE conversation_id=?1",
            params![conversation, answer, now_ms()],
        )?;
        let payload = json!({"accept": accept}).to_string();
        tx.execute(
            INSERT_EVENT,
            params![conversation, NO_ID, NO_ID, "review_offer_answered", payload],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn offer_state(db: &Connection, conversation: &str) -> Result<String> {
    let found = db
        .query_row(
            "SELECT state FROM review_offers WHERE conversation_id=?1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    found.ok_or_else(|| Error::Invalid("this session holds no review offer".into()))
}

fn decided(db: &Connection, identity: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM review_offers WHERE identity=?1)",
        [identity],
        |row| row.get(0),
    )?)
}

/// Whether any conversation belongs to the repository `identity`, in whichever
/// of its worktrees. A path without a recorded identity is resolved now.
fn has_conversation(db: &Connection, identity: &str) -> Result<bool> {
    let mut statement = db.prepare(
        "SELECT DISTINCT c.project,p.identity FROM conversations c
         LEFT JOIN project_identities p ON p.project=c.project",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let project: String = row.get(0)?;
        let recorded: Option<String> = row.get(1)?;
        let found = recorded.or_else(|| paths::project_identity(Path::new(&project)).ok());
        if found.as_deref() == Some(identity) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Asked before the new conversation exists. A project without source code
/// stays undecided, so that a later first conversation can still be offered.
fn offer_for(db: &Connection, identity: &str, size: Option<ProjectSize>) -> Result<Option<Offer>> {
    if decided(db, identity)? {
        return Ok(None);
    }
    if has_conversation(db, identity)? {
        return Ok(Some(Offer::Never));
    }
    Ok(size.map(Offer::Open))
}

fn record_offer(
    tx: &Transaction<'_>,
    identity: &str,
    conversation: &str,
    offer: Offer,
) -> Result<()> {
    let (state, holder, size) = match offer {
        Offer::Open(size) => ("open", Some(conversation), Some(size)),
        Offer::Never => ("not_offered", None, None),
    };
    let files = size.map(|size| size.files as i64);
    let lines = size.map(|size| size.lines as i64);
    tx.execute(
        "INSERT INTO review_offers(identity,state,conversation_id,files,lines,created_ms,updated_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?6)",
        params![identity, state, holder, files, lines, now_ms()],
    )?;
    if let Some(size) = size {
        let payload = json!(size).to_string();
        tx.execute(
            INSERT_EVENT,
            params![conversation, NO_ID, NO_ID, "review_offered", payload],
        )?;
    }
    Ok(())
}
