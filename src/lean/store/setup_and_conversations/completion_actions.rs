use super::*;
use crate::lean::daemon::{CompletionActionReceipt, SessionActionKind, SessionActionResult};
use rusqlite::{Transaction, TransactionBehavior};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
struct ContinuationRequest {
    message: i64,
    completion: i64,
}

struct ContinuationTurn {
    completion: i64,
    requests: Vec<ContinuationRequest>,
    ambiguous: bool,
}

impl ContinuationTurn {
    fn capture(
        &mut self,
        pending: &[ContinuationRequest],
        members: Option<&[Value]>,
        comment_turn: bool,
        upto: i64,
    ) {
        self.ambiguous = members.is_none() && comment_turn && !pending.is_empty();
        self.requests = pending
            .iter()
            .copied()
            .filter(|request| match members {
                Some(messages) => messages
                    .iter()
                    .any(|message| message.as_i64() == Some(request.message)),
                // Legacy comment turns consume comments, even when their
                // message cutoff also includes an earlier action request.
                None => !comment_turn && request.message <= upto,
            })
            .collect();
    }
}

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
            !self.completion_continued(tx, conversation, completion)?,
            "completion was already continued",
        )
    }

    // Tagged results follow their turn's captured completion or request.
    // Older turnless results first resolve against pending requests.
    fn completion_continued(
        &self,
        tx: &Transaction<'_>,
        conversation: &str,
        completion: i64,
    ) -> Result<bool> {
        let last_result: Option<i64> = tx.query_row(
            "SELECT MAX(seq) FROM events
             WHERE conversation_id=?1 AND seq>?2 AND kind='session_action_result'
             AND json_extract(payload,'$.action')='continue_work'
             AND json_type(payload,'$.result') IS NOT NULL",
            params![conversation, completion],
            |row| row.get(0),
        )?;
        let Some(last_result) = last_result else {
            return Ok(false);
        };
        let mut statement = tx.prepare(
            "SELECT e.seq,e.kind,e.payload,e.turn_id,t.role,t.upto_message FROM events e
             LEFT JOIN turns t ON t.id=e.turn_id AND t.conversation_id=e.conversation_id
                 AND t.role IN (?3,?4)
             WHERE e.conversation_id=?1 AND e.seq<=?2 AND (
                 e.kind='session_completed'
                 OR (e.kind='message' AND json_extract(e.payload,'$.author')='user'
                     AND COALESCE(json_type(e.payload,'$.internal'),'null')<>'true')
                 OR (e.kind IN ('turn_queued','turn_started','turn_finished') AND t.id IS NOT NULL)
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
        let mut comment_messages = HashSet::new();
        let mut pending = Vec::<ContinuationRequest>::new();
        let mut turns = HashMap::<String, ContinuationTurn>::new();
        let mut continued = false;
        let mut recorded_request = false;
        while let Some(row) = events.next()? {
            match row.get::<_, String>(1)?.as_str() {
                "session_completed" => {
                    latest = row.get(0)?;
                    comment_messages.clear();
                }
                "message" if latest > 0 => {
                    let payload =
                        self.hydrate_event_payload("message", &row.get::<_, String>(2)?)?;
                    let text = payload["text"].as_str().unwrap_or_default();
                    let message = payload["seq"].as_i64().filter(|seq| *seq > 0);
                    if let Some(message) = message
                        && text.starts_with(crate::lean::COMMENT_PREFIX)
                    {
                        comment_messages.insert(message);
                        continue;
                    }
                    pending.retain(|request| request.completion == latest);
                    if let Some(message) = message
                        && text == SessionActionKind::ContinueWork.request_text()
                    {
                        pending.push(ContinuationRequest {
                            message,
                            completion: latest,
                        });
                    }
                }
                "turn_queued" | "turn_started" => {
                    use std::collections::hash_map::Entry;
                    let payload: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                    let members = payload["action_messages"].as_array().map(Vec::as_slice);
                    let turn = match turns.entry(row.get(3)?) {
                        Entry::Vacant(entry) => entry.insert(ContinuationTurn {
                            completion: latest,
                            requests: Vec::new(),
                            ambiguous: false,
                        }),
                        Entry::Occupied(entry) if members.is_some() => entry.into_mut(),
                        Entry::Occupied(_) => continue,
                    };
                    let upto = row.get(5)?;
                    let comment_turn = comment_messages.contains(&upto)
                        || row.get::<_, String>(4)? == crate::lean::COMMENT_ORCHESTRATOR;
                    turn.capture(&pending, members, comment_turn, upto);
                }
                "turn_finished" => {
                    let id: String = row.get(3)?;
                    if let Some(turn) = turns.get(&id) {
                        pending.retain(|request| {
                            !turn
                                .requests
                                .iter()
                                .any(|owned| owned.message == request.message)
                        });
                    }
                }
                "session_action_result" => {
                    let id: Option<String> = row.get(3)?;
                    let (requests, fallback) = match id.as_ref() {
                        None => (pending.as_slice(), latest),
                        Some(id) => match turns.get(id) {
                            Some(turn) if !turn.ambiguous => {
                                (turn.requests.as_slice(), turn.completion)
                            }
                            _ => continue,
                        },
                    };
                    let (origin, target) = match requests {
                        [request] => (Some(*request), request.completion),
                        [] if id.is_none() => (None, fallback),
                        [] if fallback == completion
                            && !recorded_request
                            && !pending.iter().any(|request| request.completion == fallback) =>
                        {
                            (None, fallback)
                        }
                        _ => continue,
                    };
                    let payload: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                    let result = serde_json::from_value(payload["result"].clone());
                    if !matches!(result, Ok(SessionActionResult::Queued { .. }))
                        && let Some(origin) = origin
                    {
                        pending.retain(|request| request.message != origin.message);
                    }
                    if target == completion {
                        recorded_request |= id.is_none() || origin.is_some();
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
