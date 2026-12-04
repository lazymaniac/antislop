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
            !self.legacy_continuation(tx, conversation, completion)?,
            "completion was already continued",
        )
    }

    // Older structured results can apply directly to the latest completion,
    // but first resolve the pending request using persisted history.
    fn legacy_continuation(
        &self,
        tx: &Transaction<'_>,
        conversation: &str,
        completion: i64,
    ) -> Result<bool> {
        let last_result: Option<i64> = tx.query_row(
            "SELECT MAX(seq) FROM events
             WHERE conversation_id=?1 AND seq>?2 AND kind='session_action_result'
             AND turn_id IS NULL AND json_extract(payload,'$.action')='continue_work'
             AND json_type(payload,'$.result') IS NOT NULL",
            params![conversation, completion],
            |row| row.get(0),
        )?;
        let Some(last_result) = last_result else {
            return Ok(false);
        };
        let mut statement = tx.prepare(
            "SELECT e.seq,e.kind,e.payload,t.upto_message,e.turn_id IS NULL FROM events e
             LEFT JOIN turns t ON t.id=e.turn_id AND t.conversation_id=e.conversation_id
                 AND t.role IN (?3,?4)
             WHERE e.conversation_id=?1 AND e.seq<=?2 AND (
                 e.kind='session_completed'
                 OR (e.kind='message' AND json_extract(e.payload,'$.author')='user'
                     AND COALESCE(json_type(e.payload,'$.internal'),'null')<>'true')
                 OR (e.kind='turn_finished' AND t.id IS NOT NULL)
                 OR (e.kind='session_action_result'
                     AND json_extract(e.payload,'$.action')='continue_work'
                     AND json_type(e.payload,'$.result') IS NOT NULL)
             ) ORDER BY e.seq",
        )?;
        let mut events = statement.query(params![
            conversation,
            last_result,
            crate::lean::ORCHESTRATOR,
            crate::lean::COMMENT_ORCHESTRATOR,
        ])?;
        let mut latest = 0;
        let mut pending = Vec::<(i64, i64)>::new();
        let mut continued = false;
        while let Some(row) = events.next()? {
            match row.get::<_, String>(1)?.as_str() {
                "session_completed" => latest = row.get(0)?,
                "message" if latest > 0 => {
                    let payload =
                        self.hydrate_event_payload("message", &row.get::<_, String>(2)?)?;
                    let text = payload["text"].as_str().unwrap_or_default();
                    let message = payload["seq"].as_i64().filter(|seq| *seq > 0);
                    if message.is_some() && text.starts_with(crate::lean::COMMENT_PREFIX) {
                        continue;
                    }
                    pending.retain(|&(_, origin)| origin == latest);
                    if let Some(message) = message
                        && text == SessionActionKind::ContinueWork.request_text()
                    {
                        pending.push((message, latest));
                    }
                }
                "turn_finished" => {
                    let upto: i64 = row.get(3)?;
                    pending.retain(|&(message, _)| message > upto);
                }
                "session_action_result" => {
                    let turnless: bool = row.get(4)?;
                    let upto: Option<i64> = row.get(3)?;
                    let mut origins = pending.iter().filter(|&&(message, _)| {
                        turnless || upto.is_some_and(|upto| message <= upto)
                    });
                    let origin = origins.next().copied();
                    if origins.next().is_some() || (!turnless && origin.is_none()) {
                        continue;
                    }
                    let payload: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                    let result = serde_json::from_value(payload["result"].clone());
                    if !matches!(result, Ok(SessionActionResult::Queued { .. }))
                        && let Some((message, _)) = origin
                    {
                        pending.retain(|&(candidate, _)| candidate != message);
                    }
                    if origin.map_or(latest, |(_, origin)| origin) == completion {
                        continued = match result {
                            Ok(SessionActionResult::Succeeded { .. }) => true,
                            Ok(SessionActionResult::Queued { message }) => message > 0,
                            _ => false,
                        };
                    }
                }
                _ => {}
            }
        }
        Ok(continued)
    }
}
