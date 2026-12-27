//! Why a conversation is paused: a `pauses` row, plus a `restart_holds` marker
//! when a daemon restart set it rather than the user.

use super::*;
use rusqlite::Transaction;
use serde_json::json;

impl Store {
    /// Pauses or continues the conversation's plan work, with its event. A
    /// pause set here is the user's, also over a restart hold.
    pub fn set_paused(&self, conversation: &str, paused: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let changed = if paused {
            let released = tx.execute(
                "DELETE FROM restart_holds WHERE conversation_id=?1",
                [conversation],
            )?;
            released + insert_pause(&tx, conversation)?
        } else {
            tx.execute(
                "DELETE FROM pauses WHERE conversation_id=?1",
                [conversation],
            )?
        };
        if changed > 0 {
            append_paused_event(&tx, conversation, paused)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Pauses a running conversation on behalf of a daemon restart and returns
    /// whether it did. An existing pause keeps its origin.
    pub(in crate::lean) fn hold_for_restart(&self, conversation: &str) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let held = insert_pause(&tx, conversation)? > 0;
        if held {
            tx.execute(
                "INSERT INTO restart_holds(conversation_id) VALUES(?1)",
                [conversation],
            )?;
            append_paused_event(&tx, conversation, true)?;
        }
        tx.commit()?;
        Ok(held)
    }

    /// Whether the conversation is paused for any reason.
    pub fn paused(&self, conversation: &str) -> Result<bool> {
        self.has_row(
            "SELECT 1 FROM pauses WHERE conversation_id=?1",
            conversation,
        )
    }

    /// Whether the user paused the conversation, not a daemon restart.
    pub fn paused_by_user(&self, conversation: &str) -> Result<bool> {
        self.has_row(
            "SELECT 1 FROM pauses WHERE conversation_id=?1
             AND conversation_id NOT IN (SELECT conversation_id FROM restart_holds)",
            conversation,
        )
    }

    /// Conversations whose running turn was cut off: it has no result, was not
    /// cancelled, and no unsettled park owns it. A woken park is restored as
    /// parked, so its turn is not interrupted work.
    pub(in crate::lean) fn conversations_with_unparked_turns(&self) -> Result<Vec<String>> {
        self.conversations_matching(
            "SELECT DISTINCT conversation_id FROM turns WHERE status='running'
             AND NOT EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=turns.id)
             AND NOT EXISTS(SELECT 1 FROM workflow_cancellations c
                            WHERE c.owner_kind='turn' AND c.owner_id=turns.id)
             AND NOT EXISTS(SELECT 1 FROM parked_turns p
                            WHERE p.turn_id=turns.id AND p.stage<>'settled')",
        )
    }

    /// Conversations with queued mail outside the inbox of every unsettled
    /// park; a parked turn keeps its own mail queued until it finishes.
    pub(in crate::lean) fn conversations_with_unparked_mail(&self) -> Result<Vec<String>> {
        self.conversations_matching(
            "SELECT DISTINCT conversation_id FROM mail
             WHERE delivered_turn IS NULL AND kind!='copy'
             AND id NOT IN (SELECT j.value FROM parked_turns p,
                              json_each(p.context,'$.attribution.inbox') j
                            WHERE p.stage<>'settled')",
        )
    }

    /// Whether the user sent a message at or after `since_ms`.
    pub(in crate::lean) fn user_wrote_since(
        &self,
        conversation: &str,
        since_ms: i64,
    ) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM messages
             WHERE conversation_id=?1 AND author='user' AND created_ms>=?2)",
            params![conversation, since_ms],
            |row| row.get(0),
        )?)
    }

    fn conversations_matching(&self, query: &str) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(query)?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn has_row(&self, query: &str, conversation: &str) -> Result<bool> {
        let row = self.db().query_row(query, [conversation], |_| Ok(()));
        Ok(row.optional()?.is_some())
    }
}

fn insert_pause(tx: &Transaction<'_>, conversation: &str) -> Result<usize> {
    Ok(tx.execute(
        "INSERT OR IGNORE INTO pauses(conversation_id) VALUES(?1)",
        [conversation],
    )?)
}

fn append_paused_event(tx: &Transaction<'_>, conversation: &str, paused: bool) -> Result<()> {
    tx.execute(
        "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms) VALUES(?1,NULL,NULL,'paused',?2,CAST(unixepoch('subsec')*1000 AS INTEGER))",
        params![conversation, json!({"paused": paused}).to_string()],
    )?;
    Ok(())
}
