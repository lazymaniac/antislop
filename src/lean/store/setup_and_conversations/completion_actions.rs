use super::*;
use crate::lean::daemon::{CompletionActionReceipt, SessionActionKind, SessionActionResult};
use rusqlite::{Transaction, TransactionBehavior};

impl Store {
    pub(in crate::lean) fn queue_completion_action(
        &self,
        conversation: &str,
        completion: u64,
        action: SessionActionKind,
        operation_id: &str,
    ) -> Result<CompletionActionReceipt> {
        let completion = i64::try_from(completion)
            .map_err(|_| Error::Invalid("completion must be a positive event sequence".into()))?;
        crate::require(
            completion > 0,
            "completion must be a positive event sequence",
        )?;
        let operation_id = uuid::Uuid::parse_str(operation_id)
            .map_err(|_| Error::Invalid("operation_id must be a UUID".into()))?
            .to_string();
        let action_key = serde_json::to_string(&action)?;
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let saved: Option<(i64, String, i64)> = tx
            .query_row(
                "SELECT completion_seq,action,message_seq FROM completion_action_receipts
                 WHERE conversation_id=?1 AND operation_id=?2",
                params![conversation, operation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((saved_completion, saved_action, message)) = saved {
            crate::require(
                completion == saved_completion && action_key == saved_action,
                "operation_id was already used for a different completion or action",
            )?;
            return Ok(CompletionActionReceipt {
                message: message as u64,
            });
        }

        self.require_active_completion(&tx, conversation, completion)?;
        // The fixed action text is small and trusted, so every part of the
        // enqueue can be retained in SQLite by this transaction.
        let text = action.request_text();
        let message = insert_message(&tx, conversation, "user", text)?;
        record_message_effects(&tx, conversation, "user", text, message)?;
        tx.execute(
            "INSERT INTO completion_action_receipts(conversation_id,operation_id,completion_seq,action,message_seq)
             VALUES(?1,?2,?3,?4,?5)",
            params![conversation, operation_id, completion, action_key, message as i64],
        )?;
        tx.commit()?;
        Ok(CompletionActionReceipt { message })
    }

    fn require_active_completion(
        &self,
        tx: &Transaction<'_>,
        conversation: &str,
        completion: i64,
    ) -> Result<()> {
        let latest: Option<(i64, bool)> = tx
            .query_row(
                "SELECT seq,COALESCE(json_extract(payload,'$.cleanup_complete')=1,0) FROM events
                 WHERE conversation_id=?1 AND kind='session_completed' ORDER BY seq DESC LIMIT 1",
                [conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        crate::require(
            latest == Some((completion, true)),
            "completion is no longer the latest completed session",
        )?;

        let mut statement = tx.prepare(
            "SELECT payload FROM events WHERE conversation_id=?1 AND seq>?2 AND kind='message'
             AND json_extract(payload,'$.author')='user'
             AND COALESCE(json_type(payload,'$.internal'),'null')<>'true'
             ORDER BY seq DESC",
        )?;
        let mut messages = statement.query(params![conversation, completion])?;
        while let Some(row) = messages.next()? {
            let encoded: String = row.get(0)?;
            let payload = self.hydrate_event_payload("message", &encoded)?;
            // Comments have their own transcript cards and leave the
            // completion available. A queued action is itself a user message.
            crate::require(
                payload["seq"].as_u64().is_some_and(|seq| seq > 0)
                    && payload["text"]
                        .as_str()
                        .is_some_and(|text| text.starts_with(crate::lean::COMMENT_PREFIX)),
                "completion was withdrawn by subsequent user input",
            )?;
        }
        crate::require(
            !legacy_continuation(tx, conversation, completion)?,
            "completion was already continued",
        )
    }
}

// Older structured continuation results could apply directly to a completion
// without a request message or an associated turn.
fn legacy_continuation(tx: &Transaction<'_>, conversation: &str, completion: i64) -> Result<bool> {
    let result: Option<String> = tx
        .query_row(
            "SELECT payload -> '$.result' FROM events
             WHERE conversation_id=?1 AND seq>?2 AND kind='session_action_result'
             AND turn_id IS NULL AND json_extract(payload,'$.action')='continue_work'
             AND json_type(payload,'$.result') IS NOT NULL ORDER BY seq DESC LIMIT 1",
            params![conversation, completion],
            |row| row.get(0),
        )
        .optional()?;
    Ok(
        match result.and_then(|result| serde_json::from_str(&result).ok()) {
            Some(SessionActionResult::Succeeded { .. }) => true,
            Some(SessionActionResult::Queued { message }) => message > 0,
            _ => false,
        },
    )
}
