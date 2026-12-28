use super::*;
use crate::lean::code_review::{HOLDS_REVIEW, Skipped};

impl Store {
    /// Stores a running review with its parts and skipped files and returns
    /// its id. A session holds one review.
    pub fn create_code_review(&self, conversation: &str, review: &NewCodeReview) -> Result<String> {
        let id = review.id.clone();
        let mut db = self.db();
        let tx = db.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM code_reviews WHERE conversation_id=?1)",
            [conversation],
            |row| row.get(0),
        )?;
        require(!exists, HOLDS_REVIEW)?;
        insert_review(&tx, conversation, review)?;
        for (position, part) in (0u32..).zip(&review.parts) {
            insert_part(&tx, &id, position, part)?;
        }
        for skipped in &review.skipped {
            insert_skipped(&tx, &id, skipped)?;
        }
        tx.commit()?;
        Ok(id)
    }
}

fn insert_review(tx: &Transaction<'_>, conversation: &str, review: &NewCodeReview) -> Result<()> {
    tx.execute(
        "INSERT INTO code_reviews(id,conversation_id,scope,snapshot,base,state,inventory,limits,revision,created_ms,updated_ms,reviewers,trifles)
         VALUES(?1,?2,?3,?4,?5,'running',?6,?7,1,?8,?8,?9,?10)",
        params![
            review.id,
            conversation,
            serde_json::to_string(&review.scope)?,
            review.snapshot,
            review.base,
            serde_json::to_string(&review.inventory)?,
            serde_json::to_string(&review.limits)?,
            now_ms(),
            review.choices.reviewers,
            review.choices.trifles
        ],
    )?;
    Ok(())
}

fn insert_part(
    tx: &Transaction<'_>,
    review: &str,
    position: u32,
    part: &NewReviewPart,
) -> Result<()> {
    let reviewer = part.reviewer.as_ref().map(serde_json::to_string);
    tx.execute(
        "INSERT INTO code_review_parts(review,position,kind,files,checks,reviewer,state,revision)
         VALUES(?1,?2,?3,?4,?5,?6,'pending',1)",
        params![
            review,
            position,
            word(part.kind)?,
            serde_json::to_string(&part.files)?,
            serde_json::to_string(&part.checks)?,
            reviewer.transpose()?
        ],
    )?;
    Ok(())
}

fn insert_skipped(tx: &Transaction<'_>, review: &str, skipped: &Skipped) -> Result<()> {
    tx.execute(
        "INSERT INTO code_review_skipped(review,path,reason,unreadable) VALUES(?1,?2,?3,?4)",
        params![review, skipped.path, skipped.reason, skipped.unreadable],
    )?;
    Ok(())
}
