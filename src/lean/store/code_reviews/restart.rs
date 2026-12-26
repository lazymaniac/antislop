//! What a start reads and changes: reviews the previous process left running,
//! and what exists to tell leftovers from.

use super::*;
use std::collections::BTreeSet;

impl Store {
    /// Interrupts every running review with its unfinished parts and returns
    /// the conversation and id of each.
    pub fn mark_running_reviews_interrupted(&self, reason: &str) -> Result<Vec<(String, String)>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let running: Vec<(String, String)> = tx
            .prepare("SELECT conversation_id,id FROM code_reviews WHERE state='running'")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (_, review) in &running {
            interrupt(&tx, review, reason)?;
        }
        tx.commit()?;
        Ok(running)
    }

    pub fn stored_review_ids(&self) -> Result<BTreeSet<String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT id FROM code_reviews")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn sessions_with_reviews(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT conversation_id FROM code_reviews")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Every project directory a session of this state has worked in.
    pub fn known_project_paths(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT project FROM project_identities UNION SELECT project FROM conversations",
        )?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

fn interrupt(tx: &Transaction<'_>, review: &str, reason: &str) -> Result<()> {
    let revision = bump(tx, review)?;
    tx.execute(
        "UPDATE code_review_parts SET state='interrupted',reason=?2,revision=?3
         WHERE review=?1 AND state IN ('pending','running')",
        params![review, reason, revision],
    )?;
    tx.execute(
        "UPDATE code_reviews SET state='interrupted',reason=?2 WHERE id=?1",
        params![review, reason],
    )?;
    Ok(())
}
