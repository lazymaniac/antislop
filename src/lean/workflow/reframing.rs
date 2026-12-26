//! The durable interview reframing record: its trusted boundary, atomic
//! write and handoff states.
use super::{Store, now_ms};
use crate::lean::COMMENT_PREFIX;
use crate::lean::content::Content;
use crate::lean::turn_result::{REFRAMING_FIELDS, TurnResult};
use crate::{Error, Result, require};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

/// The trusted boundary of the active interview entry for `turn`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReframingBoundary {
    pub entry_seq: u64,
    pub source_seq: u64,
    pub source_boundary: u64,
    pub source_message_seqs: Vec<u64>,
    pub already_recorded: bool,
}

/// Compact handoff metadata for a recorded reframing; the event payload is
/// the consumer contract for the five fields and source references.
#[derive(Debug, Clone, PartialEq)]
pub struct InterviewReframingRecord {
    pub entry_seq: u64,
    pub event_seq: u64,
    pub origin_turn: String,
    pub source_seq: u64,
    pub state: String,
    pub claimed_turn: Option<String>,
    pub claimed_session: Option<String>,
    pub completed_turn: Option<String>,
    pub completed_session: Option<String>,
    pub payload: Value,
}

impl Store {
    /// Classifies the exact active turn: only a running orchestrator turn in
    /// an open interview at a user message has a boundary, and
    /// `already_recorded` tells whether its entry can still reframe. An
    /// interview already past that point (its scope was submitted, or it
    /// predates reframing and asked a question) has none and continues as is.
    pub fn interview_reframing_boundary(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<Option<ReframingBoundary>> {
        reframing_boundary(self, &self.db(), conversation, turn)
    }

    /// Atomically records the typed result, the one `interview_reframing`
    /// event and the pending handoff. Identical replay is idempotent;
    /// a conflicting submission or a failed write leaves no partial state.
    pub fn record_interview_reframing(
        &self,
        conversation: &str,
        turn: &str,
        result: &TurnResult,
    ) -> Result<bool> {
        let fields = result.validated_reframing_fields()?;
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let mut written = Vec::new();
        let outcome = (|| -> Result<bool> {
            let tx = db.transaction()?;
            let Some(boundary) = reframing_boundary(self, &tx, conversation, turn)? else {
                return Err(Error::Invalid(
                    "submit_reframing requires the active orchestrator turn at a user message in an open interview".into(),
                ));
            };
            let encoded = serde_json::to_string(result)?;
            let previous: Option<String> = tx
                .query_row(
                    "SELECT result FROM agent_results WHERE turn_id=?1",
                    [turn],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(previous) = &previous {
                require(*previous == encoded, "turn already has a different result")?;
            }
            let existing: Option<i64> = tx.query_row(
                "SELECT event_seq FROM interview_reframings WHERE entry_seq=?1 AND conversation_id=?2",
                params![boundary.entry_seq as i64, conversation],
                |row| row.get(0),
            ).optional()?;
            if let Some(event_seq) = existing {
                let stored: String = tx.query_row(
                    "SELECT payload FROM events WHERE seq=?1",
                    [event_seq],
                    |row| row.get(0),
                )?;
                let payload = self.hydrate_event_payload("interview_reframing", &stored)?;
                require(
                    reframing_fields(&payload)? == fields,
                    "this interview entry already has a different reframing; one record per entry",
                )?;
                if previous.is_none() {
                    // A replay may arrive on a fresh turn after a restart. Keep
                    // its typed result, but never append another history event.
                    tx.execute(
                        "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                        params![turn, encoded],
                    )?;
                }
                tx.commit()?;
                return Ok(true);
            }
            let role: String =
                tx.query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
                    row.get(0)
                })?;
            let mut payload = json!({
                "version": 1,
                "entry_seq": boundary.entry_seq,
                "source_seq": boundary.source_seq,
                "source_boundary": boundary.source_boundary,
                "source_message_seqs": boundary.source_message_seqs,
                "origin_turn": turn,
                "origin_role": role,
                "conversation_id": conversation,
            });
            for (field, value) in REFRAMING_FIELDS.iter().zip(fields) {
                let encoded_value = self.content.encode(value)?;
                written.push(Content::reference(&encoded_value)?);
                payload[*field] = encoded_value.into();
            }
            let source_rows =
                source_message_rows(&tx, conversation, &boundary.source_message_seqs)?;
            let primary = source_rows
                .iter()
                .find(|(seq, _)| *seq == boundary.source_seq)
                .ok_or_else(|| Error::Invalid("reframing source message is missing".into()))?;
            payload["source_text"] = primary.1.clone().into();
            let mut source_messages = Vec::new();
            for (seq, stored) in source_rows {
                let mut statement = tx.prepare("SELECT image_id,mime_type,bytes,name FROM message_images WHERE message_seq=?1 ORDER BY image_id")?;
                let images = statement.query_map([seq as i64], |row| {
                    Ok(json!({"image_id":row.get::<_,String>(0)?,"mime_type":row.get::<_,String>(1)?,"bytes":row.get::<_,i64>(2)?,"name":row.get::<_,String>(3)?}))
                })?.collect::<std::result::Result<Vec<_>, _>>()?;
                source_messages.push(json!({"seq":seq,"text":stored,"images":images}));
            }
            payload["source_messages"] = source_messages.into();
            if previous.is_none() {
                tx.execute(
                    "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                    params![turn, encoded],
                )?;
            }
            tx.execute(
                "INSERT INTO events(conversation_id,turn_id,kind,payload,created_ms) VALUES(?1,?2,'interview_reframing',?3,?4)",
                params![conversation, turn, payload.to_string(), now_ms()],
            )?;
            let event_seq = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO interview_reframings(entry_seq,conversation_id,event_seq,origin_turn,source_seq,state,created_ms,updated_ms) VALUES(?1,?2,?3,?4,?5,'pending',?6,?6)",
                params![boundary.entry_seq as i64, conversation, event_seq, turn, boundary.source_seq as i64, now_ms()],
            )?;
            tx.commit()?;
            Ok(true)
        })();
        if outcome.is_err() {
            for reference in written {
                if let Ok(path) = self.content.path(&reference) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        outcome
    }

    /// The record for the current interview entry, if one was recorded.
    pub fn active_interview_reframing(
        &self,
        conversation: &str,
    ) -> Result<Option<InterviewReframingRecord>> {
        let db = self.db();
        let Some(entry) = interview_entry(&db, conversation)? else {
            return Ok(None);
        };
        reframing_record(self, &db, conversation, entry.seq)
    }

    /// Pending handoffs for a conversation, oldest first.
    pub fn pending_interview_reframings(
        &self,
        conversation: &str,
    ) -> Result<Vec<InterviewReframingRecord>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT entry_seq FROM interview_reframings WHERE conversation_id=?1 AND state IN ('pending','claimed') ORDER BY created_ms,entry_seq")?;
        let entries: Vec<u64> = statement
            .query_map([conversation], |row| row.get::<_, i64>(0).map(|v| v as u64))?
            .collect::<std::result::Result<_, _>>()?;
        entries
            .into_iter()
            .map(|entry| {
                reframing_record(self, &db, conversation, entry)?
                    .ok_or_else(|| Error::Invalid("pending reframing record missing".into()))
            })
            .collect()
    }

    /// Binds a pending handoff to a fresh turn/session, idempotently for the
    /// same binding. A claim whose turn ended without completing (a crash or
    /// cancellation) may be taken over by a later turn. Returns the state.
    pub fn bind_interview_reframing(
        &self,
        conversation: &str,
        entry_seq: u64,
        turn: &str,
        session: &str,
    ) -> Result<String> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let (role, status, owner, bound_session, rowid): (
            String,
            String,
            String,
            Option<String>,
            i64,
        ) = tx.query_row(
            "SELECT role,status,conversation_id,session_id,rowid FROM turns WHERE id=?1",
            [turn],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        require(
            owner == conversation
                && matches!(role.as_str(), "orchestrator" | "comment-orchestrator")
                && status == "running",
            "fresh reframing handoff requires a running orchestrator turn in this conversation",
        )?;
        require(
            !session.trim().is_empty(),
            "reframing handoff session is required",
        )?;
        if let Some(bound_session) = bound_session {
            require(
                bound_session == session,
                "reframing handoff session does not belong to the fresh turn",
            )?;
        }
        let context_session: Option<String> = tx.query_row(
            "SELECT COALESCE(provider_session_id,provider_thread_id) FROM run_contexts WHERE turn_id=?1",
            [turn],
            |row| row.get(0),
        ).optional()?.flatten();
        if let Some(context_session) = context_session {
            require(
                context_session == session,
                "reframing handoff session does not match the turn context",
            )?;
        }
        let (state, origin_turn, origin_rowid, origin_session): (String, String, i64, Option<String>) = tx.query_row(
            "SELECT h.state,t.id,t.rowid,t.session_id FROM interview_reframings h JOIN turns t ON t.id=h.origin_turn WHERE h.entry_seq=?1 AND h.conversation_id=?2",
            params![entry_seq as i64, conversation],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        require(
            turn != origin_turn && rowid > origin_rowid,
            "reframing handoff requires a fresh later turn",
        )?;
        require(
            origin_session.as_deref() != Some(session),
            "reframing handoff requires a session other than the one that reframed",
        )?;
        if state == "completed" {
            return Err(Error::Invalid(
                "reframing handoff is already completed".into(),
            ));
        }
        if state == "claimed" {
            let (bound_turn, bound_session, abandoned): (String, String, bool) = tx.query_row(
                "SELECT h.claimed_turn,h.claimed_session,t.status NOT IN ('running','parked') FROM interview_reframings h JOIN turns t ON t.id=h.claimed_turn WHERE h.entry_seq=?1",
                [entry_seq as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if bound_turn == turn && bound_session == session {
                return Ok("claimed".into());
            }
            require(
                bound_turn != turn && abandoned,
                "reframing handoff is claimed by a different turn/session",
            )?;
        }
        tx.execute("UPDATE interview_reframings SET state='claimed',claimed_turn=?3,claimed_session=?4,updated_ms=?5 WHERE entry_seq=?1 AND conversation_id=?2 AND state<>'completed'", params![entry_seq as i64, conversation, turn, session, now_ms()])?;
        tx.commit()?;
        Ok("claimed".into())
    }

    /// Completes a handoff only against its claimed fresh turn/session.
    pub fn complete_interview_reframing(
        &self,
        conversation: &str,
        entry_seq: u64,
        turn: &str,
        session: &str,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let owner: String = tx.query_row(
            "SELECT conversation_id FROM turns WHERE id=?1",
            [turn],
            |row| row.get(0),
        )?;
        require(
            owner == conversation && !session.trim().is_empty(),
            "reframing handoff turn/session does not belong to this conversation",
        )?;
        let (state, claimed_turn, claimed_session, completed_turn, completed_session): (String, Option<String>, Option<String>, Option<String>, Option<String>) = tx.query_row(
            "SELECT state,claimed_turn,claimed_session,completed_turn,completed_session FROM interview_reframings WHERE entry_seq=?1 AND conversation_id=?2",
            params![entry_seq as i64, conversation], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if state == "completed" {
            require(
                completed_turn.as_deref() == Some(turn)
                    && completed_session.as_deref() == Some(session),
                "reframing handoff was completed by a different turn/session",
            )?;
            return Ok(());
        }
        require(
            state == "claimed"
                && claimed_turn.as_deref() == Some(turn)
                && claimed_session.as_deref() == Some(session),
            "reframing handoff must be bound to this turn/session before completion",
        )?;
        tx.execute("UPDATE interview_reframings SET state='completed',completed_turn=?3,completed_session=?4,updated_ms=?5 WHERE entry_seq=?1 AND conversation_id=?2 AND state='claimed'", params![entry_seq as i64, conversation, turn, session, now_ms()])?;
        tx.commit()?;
        Ok(())
    }
}

/// Completes a claimed handoff in the transaction that applies the fresh
/// turn's question or requirements, so a daemon stop between the two cannot
/// run the handoff again.
pub(super) fn retire_claimed_reframing(tx: &Transaction<'_>, conversation: &str) -> Result<()> {
    tx.execute(
        "UPDATE interview_reframings SET state='completed',completed_turn=claimed_turn,completed_session=claimed_session,updated_ms=?2 WHERE conversation_id=?1 AND state='claimed'",
        params![conversation, now_ms()],
    )?;
    Ok(())
}

/// The original messages as stored; a content reference stays a reference.
fn source_message_rows(
    tx: &Transaction<'_>,
    conversation: &str,
    sequences: &[u64],
) -> Result<Vec<(u64, String)>> {
    let mut rows = Vec::with_capacity(sequences.len());
    for seq in sequences {
        let stored: String = tx
            .query_row(
                "SELECT text FROM messages WHERE seq=?1 AND conversation_id=?2 AND author='user'",
                params![*seq as i64, conversation],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid("reframing source message is missing".into()))?;
        rows.push((*seq, stored));
    }
    Ok(rows)
}

fn reframing_fields(payload: &Value) -> Result<Vec<String>> {
    REFRAMING_FIELDS
        .iter()
        .map(|field| {
            payload[field]
                .as_str()
                .map(str::to_owned)
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    Error::Invalid(format!("{field}: recorded reframing field is missing"))
                })
        })
        .collect()
}

fn reframing_record(
    store: &Store,
    db: &Connection,
    conversation: &str,
    entry_seq: u64,
) -> Result<Option<InterviewReframingRecord>> {
    let row = db
        .query_row(
            "SELECT event_seq,origin_turn,state,source_seq,claimed_turn,claimed_session,completed_turn,completed_session FROM interview_reframings WHERE entry_seq=?1 AND conversation_id=?2",
            params![entry_seq as i64, conversation],
            |row| {
                Ok(InterviewReframingRecord {
                    entry_seq,
                    event_seq: row.get::<_, i64>(0)? as u64,
                    origin_turn: row.get(1)?,
                    state: row.get(2)?,
                    source_seq: row.get::<_, i64>(3)? as u64,
                    claimed_turn: row.get(4)?,
                    claimed_session: row.get(5)?,
                    completed_turn: row.get(6)?,
                    completed_session: row.get(7)?,
                    payload: Value::Null,
                })
            },
        )
        .optional()?;
    let Some(mut record) = row else {
        return Ok(None);
    };
    let stored: String = db.query_row(
        "SELECT payload FROM events WHERE seq=?1",
        [record.event_seq as i64],
        |r| r.get(0),
    )?;
    record.payload = store.hydrate_event_payload("interview_reframing", &stored)?;
    Ok(Some(record))
}

#[derive(Debug, Clone)]
struct InterviewEntry {
    seq: u64,
    previous_seq: u64,
    source_seq: Option<u64>,
    restart: bool,
    /// Opened by a build that marks entries, so it could have reframed.
    marked: bool,
}

/// Find the workflow event which opened the current interview entry. New
/// entries carry an explicit marker; the transition fallback keeps schema-17
/// databases with existing interviews readable without inferring entries from
/// an empty summary (questions and scope summaries also use that field).
fn interview_entry(db: &Connection, conversation: &str) -> Result<Option<InterviewEntry>> {
    let interviewing: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_workflow WHERE conversation_id=?1 AND phase='interview')",
        [conversation],
        |row| row.get(0),
    )?;
    if !interviewing {
        return Ok(None);
    }
    let mut statement = db.prepare(
        "SELECT seq,payload FROM events WHERE conversation_id=?1 AND kind='workflow' ORDER BY seq",
    )?;
    let rows = statement
        .query_map([conversation], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut previous_phase: Option<String> = None;
    let mut previous_seq = 0;
    let mut candidates = Vec::new();
    for (seq, encoded) in rows {
        let payload: Value = serde_json::from_str(&encoded)?;
        let phase = payload["phase"].as_str().unwrap_or_default().to_owned();
        let marked = payload["interview_entry"].as_bool() == Some(true);
        let transition = phase == "interview" && previous_phase.as_deref() != Some("interview");
        if phase == "interview" && (marked || transition) {
            candidates.push(InterviewEntry {
                seq,
                previous_seq,
                source_seq: payload["source_seq"].as_u64(),
                restart: payload["source_seq"].as_u64().is_some()
                    || (previous_phase.is_some() && !marked),
                marked,
            });
        }
        previous_phase = Some(phase);
        previous_seq = seq;
    }
    Ok(candidates.pop())
}

fn reframing_boundary(
    store: &Store,
    db: &Connection,
    conversation: &str,
    turn: &str,
) -> Result<Option<ReframingBoundary>> {
    let info: Option<(String, String, i64)> = db
        .query_row(
            "SELECT role,status,upto_message FROM turns WHERE id=?1 AND conversation_id=?2",
            params![turn, conversation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((role, status, upto)) = info else {
        return Ok(None);
    };
    if status != "running"
        || !matches!(role.as_str(), "orchestrator" | "comment-orchestrator")
        || upto <= 0
    {
        return Ok(None);
    }
    // A runtime notice at the turn's boundary does not move the request: the
    // gate follows the newest user message the turn covers.
    let Some(upto) = db
        .query_row(
            "SELECT MAX(seq) FROM messages WHERE conversation_id=?1 AND author='user' AND seq<=?2",
            params![conversation, upto],
            |row| row.get::<_, Option<i64>>(0),
        )?
        .map(|seq| seq as u64)
    else {
        return Ok(None);
    };
    // A stale running turn must not win a race with the active orchestrator.
    let active: Option<String> = db
        .query_row(
            "SELECT id FROM turns WHERE conversation_id=?1 AND status='running' AND role IN ('orchestrator','comment-orchestrator') ORDER BY rowid DESC LIMIT 1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    if active.as_deref() != Some(turn) {
        return Ok(None);
    }
    let Some(entry) = interview_entry(db, conversation)? else {
        return Ok(None);
    };
    let already_recorded: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM interview_reframings WHERE entry_seq=?1 AND conversation_id=?2)",
        params![entry.seq as i64, conversation],
        |row| row.get(0),
    )?;
    // Within an interview, a later workflow event always carries a summary.
    let past_reframing: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND seq>?2
           AND (kind='workflow' OR (?3 AND kind IN ('interview_question','user_decision_requested'))))",
        params![conversation, entry.seq as i64, !entry.marked],
        |row| row.get(0),
    )?;
    if past_reframing && !already_recorded {
        return Ok(None);
    }
    // CROSS JOIN keeps the bounded event range outermost; each message is
    // then a primary-key lookup.
    let mut statement = db.prepare(
        "SELECT m.seq,m.text,e.seq FROM events e CROSS JOIN messages m ON m.seq=json_extract(e.payload,'$.seq') WHERE e.conversation_id=?1 AND e.seq>?2 AND e.kind='message' AND m.conversation_id=?1 AND m.author='user' ORDER BY m.seq",
    )?;
    let messages = statement
        .query_map(params![conversation, entry.previous_seq as i64], |row| {
            Ok((
                row.get::<_, i64>(0)? as u64,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)? as u64,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let before = if entry.restart {
        messages
            .iter()
            .filter(|(seq, _, event_seq)| {
                *event_seq < entry.seq && *event_seq > entry.previous_seq && *seq <= upto
            })
            .max_by_key(|(seq, _, _)| *seq)
            .map(|(seq, _, _)| *seq)
    } else {
        None
    };
    let before = entry.source_seq.or(before);
    let mut source_message_seqs = Vec::new();
    if let Some(seq) = before {
        source_message_seqs.push(seq);
    }
    for (seq, _, event_seq) in &messages {
        if *event_seq > entry.seq && *seq <= upto && before != Some(*seq) {
            source_message_seqs.push(*seq);
        }
    }
    source_message_seqs.sort_unstable();
    source_message_seqs.dedup();
    if !source_message_seqs.contains(&upto) {
        return Ok(None);
    }
    let mut source_seq = entry.source_seq;
    if source_seq.is_none() {
        for seq in &source_message_seqs {
            let stored = messages
                .iter()
                .find(|(candidate, _, _)| candidate == seq)
                .map(|(_, text, _)| text)
                .expect("source sequence comes from messages");
            let text = store.content.decode(stored)?;
            if is_reframing_source_text(&text) {
                source_seq = Some(*seq);
                break;
            }
        }
    }
    let Some(source_seq) = source_seq else {
        return Ok(None);
    };
    if !source_message_seqs.contains(&source_seq) {
        return Ok(None);
    }
    Ok(Some(ReframingBoundary {
        entry_seq: entry.seq,
        source_seq,
        source_boundary: upto,
        source_message_seqs,
        already_recorded,
    }))
}

fn is_reframing_source_text(text: &str) -> bool {
    !text.starts_with(COMMENT_PREFIX)
        && !text.starts_with("Interview answer (")
        && !text.starts_with("__runtime_preflight ")
}
