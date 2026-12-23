//! Durable interview checkpoint. Every conversation starts in its interview.
use super::{Store, now_ms};
use crate::lean::PLANNER_DECISION_PREFIX;
use crate::{Result, require};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

#[cfg(test)]
#[path = "workflow/tests.rs"]
mod tests;

#[derive(Debug, Serialize)]
pub struct Workflow {
    pub phase: String,
    pub summary: String,
    pub upto_message: u64,
}

impl Workflow {
    pub fn interviewing(&self) -> bool {
        self.phase == "interview"
    }

    pub fn planning(&self) -> bool {
        self.phase == "planning"
    }
}

impl Store {
    #[cfg(test)]
    pub(crate) fn confirm_scope_for_test(&self, conversation: &str) {
        assert!(!self.finish_interview(conversation).unwrap());
        let request = self
            .events_since(conversation, 0, 100)
            .unwrap()
            .into_iter()
            .rev()
            .find(|event| event.kind == "scope_confirmation_requested")
            .unwrap();
        let question: crate::lean::interview::Question =
            serde_json::from_value(request.payload["question"].clone()).unwrap();
        self.add_message(
            conversation,
            "user",
            &format!("Interview answer ({})\nAnswer: Confirm scope", question.id),
        )
        .unwrap();
        assert!(self.workflow(conversation).unwrap().planning());
    }

    pub fn workflow(&self, conversation: &str) -> Result<Workflow> {
        self.find_workflow(conversation)?
            .ok_or_else(|| crate::Error::Invalid("conversation has no workflow".into()))
    }

    pub(in crate::lean) fn find_workflow(&self, conversation: &str) -> Result<Option<Workflow>> {
        Ok(self
            .db()
            .query_row(
                "SELECT phase,summary,upto_message FROM session_workflow WHERE conversation_id=?1",
                [conversation],
                |r| {
                    Ok(Workflow {
                        phase: r.get(0)?,
                        summary: r.get(1)?,
                        upto_message: r.get::<_, i64>(2)? as u64,
                    })
                },
            )
            .optional()?)
    }

    /// Execution decisions are independent of worker questions and workflow approval.
    pub fn ask_user_decision(
        &self,
        conversation: &str,
        question: &crate::lean::interview::Question,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        Self::write_user_decision(&tx, conversation, question)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn write_user_decision(
        tx: &rusqlite::Transaction<'_>,
        conversation: &str,
        question: &crate::lean::interview::Question,
    ) -> Result<()> {
        question.validate()?;
        let payload = serde_json::to_string(question)?;
        crate::require(payload.len() <= 16384, "user decision exceeds 16 KiB")?;
        let previous: Option<String> = tx.query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='user_decision_requested' AND json_extract(payload,'$.id')=?2 ORDER BY seq DESC LIMIT 1",
            params![conversation, question.id], |row| row.get(0),
        ).optional()?;
        if let Some(previous) = previous {
            crate::require(
                previous == payload,
                "decision id already used for another question; use a new id",
            )?;
        } else {
            tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'user_decision_requested',?2,?3)", params![conversation,payload,now_ms()])?;
        }
        Ok(())
    }

    /// The decision put to the user now: the newest one, until an answer
    /// names it. A newer decision supersedes an unanswered older one, which
    /// the interface no longer shows either. `None` when none was ever asked.
    pub(in crate::lean) fn latest_user_decision(
        &self,
        conversation: &str,
    ) -> Result<Option<crate::lean::interview::Question>> {
        let latest: Option<String> = self
            .db()
            .query_row(
                "SELECT payload FROM events WHERE conversation_id=?1 AND kind='user_decision_requested' ORDER BY seq DESC LIMIT 1",
                [conversation],
                |row| row.get(0),
            )
            .optional()?;
        latest
            .map(|payload| serde_json::from_str(&payload).map_err(crate::Error::from))
            .transpose()
    }

    pub fn open_user_decision(
        &self,
        conversation: &str,
    ) -> Result<Option<Option<crate::lean::interview::Question>>> {
        let Some(question) = self.latest_user_decision(conversation)? else {
            return Ok(None);
        };
        let answer = format!("Interview answer ({})\n", question.id);
        let answered = self
            .messages_by(conversation, "user", 0)?
            .iter()
            .any(|message| message.text.starts_with(&answer));
        Ok(Some((!answered).then_some(question)))
    }

    /// The planner's own decision that still holds a plan: the newest
    /// decision, raised by the planner, unanswered, with no newer user
    /// message showing the user has moved on. Decisions of other authors,
    /// answered decisions, and questions superseded by newer user input no
    /// longer block, so a stale or unrelated decision cannot wedge
    /// `submit_plan` fail-closed.
    pub(in crate::lean) fn blocking_planner_decision(
        &self,
        conversation: &str,
    ) -> Result<Option<crate::lean::interview::Question>> {
        let Some(question) = self.latest_user_decision(conversation)? else {
            return Ok(None);
        };
        // Only the planner's own decision is the planner's to wait on.
        if !question.id.starts_with(PLANNER_DECISION_PREFIX) {
            return Ok(None);
        }
        // An answered decision does not block.
        if !matches!(self.open_user_decision(conversation)?, Some(Some(_))) {
            return Ok(None);
        }
        // A user message after the question means the user moved on without
        // answering it; the runtime has already handed that message to the
        // planner, so the stale question no longer holds the plan.
        let superseded: bool = self.db().query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM events later
                 WHERE later.conversation_id=?1
                   AND later.kind='message'
                   AND json_extract(later.payload,'$.author')='user'
                   AND later.seq > (SELECT MAX(seq) FROM events
                                    WHERE conversation_id=?1 AND kind='user_decision_requested'))",
            [conversation],
            |row| row.get(0),
        )?;
        Ok((!superseded).then_some(question))
    }

    /// Whether the planner still owes this planning cycle its first plan: the
    /// conversation is planning, and no plan was drafted since the interview
    /// that led here ended. Plans of earlier cycles do not count.
    pub fn awaiting_first_plan(&self, conversation: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT w.phase='planning' AND NOT EXISTS(
                 SELECT 1 FROM tasks t WHERE t.conversation_id=?1 AND t.created_ms >= COALESCE(
                     (SELECT max(created_ms) FROM events
                      WHERE conversation_id=?1 AND kind='workflow'
                        AND json_extract(payload,'$.phase')='planning'),0))
             FROM session_workflow w WHERE w.conversation_id=?1",
            [conversation],
            |row| row.get(0),
        )?)
    }

    pub fn ask_interview_question(
        &self,
        conversation: &str,
        question: &crate::lean::interview::Question,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let changed = tx.execute(
            "UPDATE session_workflow SET summary='' WHERE conversation_id=?1 AND phase='interview'",
            [conversation],
        )?;
        require(changed == 1, "session is not in interview")?;
        tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'interview_question',?2,?3)", params![conversation,serde_json::to_string(question)?,now_ms()])?;
        retire_claimed_reframing(&tx, conversation)?;
        tx.commit()?;
        Ok(())
    }

    pub fn interview_summary(&self, conversation: &str, summary: &str, upto: u64) -> Result<()> {
        self.interview_summary_with_title(conversation, summary, "", upto)
    }

    pub(in crate::lean) fn interview_summary_with_title(
        &self,
        conversation: &str,
        summary: &str,
        title: &str,
        upto: u64,
    ) -> Result<()> {
        require(!summary.trim().is_empty(), "requirements summary is empty")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        use unicode_segmentation::UnicodeSegmentation;
        let title = if title.trim().is_empty() {
            summary
                .unicode_words()
                .take(8)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            title.trim().to_owned()
        };
        require(
            title.graphemes(true).count() <= 80,
            "requirements title exceeds 80 graphemes",
        )?;
        tx.execute("INSERT INTO session_titles(conversation,title) VALUES(?1,?2) ON CONFLICT(conversation) DO UPDATE SET title=excluded.title",params![conversation,title])?;
        let changed = tx.execute("UPDATE session_workflow SET summary=?2,upto_message=?3 WHERE conversation_id=?1 AND phase='interview'", params![conversation,summary,upto as i64])?;
        require(changed == 1, "session is not in interview")?;
        tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'workflow',?2,?3)",
            params![conversation,serde_json::json!({"phase":"interview","summary":summary,"upto_message":upto}).to_string(),now_ms()])?;
        retire_claimed_reframing(&tx, conversation)?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn set_session_branch_name(
        &self,
        conversation: &str,
        branch: &str,
    ) -> Result<()> {
        crate::lean::turn_result::validate_session_branch_name(branch)?;
        self.db().execute(
            "INSERT INTO session_branch_names(conversation,branch) VALUES(?1,?2) ON CONFLICT(conversation) DO UPDATE SET branch=excluded.branch",
            params![conversation, branch],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn session_branch_name(
        &self,
        conversation: &str,
    ) -> Result<Option<String>> {
        self.db()
            .query_row(
                "SELECT branch FROM session_branch_names WHERE conversation=?1",
                [conversation],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub(in crate::lean) fn session_title(&self, conversation: &str) -> Result<Option<String>> {
        self.db()
            .query_row(
                "SELECT title FROM session_titles WHERE conversation=?1",
                [conversation],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Finishing the interview requests scope confirmation, then queues planning
    /// atomically only after the user confirms the current summary.
    pub fn finish_interview(&self, conversation: &str) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let Some((summary, upto_message)) = current_interview(&tx, conversation)? else {
            return Ok(false);
        };
        let latest_user: Option<(u64, String)> = tx
            .query_row(
                "SELECT seq, text FROM messages WHERE conversation_id=?1 AND author='user' ORDER BY seq DESC LIMIT 1",
                [conversation],
                |row| Ok((row.get::<_, i64>(0)? as u64, self.content.sql_text(row, 1)?)),
            )
            .optional()?;
        let latest_user_seq = latest_user.as_ref().map_or(0, |(seq, _)| *seq);
        if summary.is_empty() {
            return Ok(false);
        }

        if scope_is_confirmed(&tx, conversation, &summary, upto_message)? {
            if promote_current_interview(&tx, conversation)? {
                queue_planning_message(&tx, conversation)?;
                tx.commit()?;
                return Ok(true);
            }
            return Ok(false);
        }

        if let Some((question, requested_summary, requested_upto, requested_title)) =
            latest_scope_confirmation(&tx, conversation)?
            && requested_summary == summary
            && requested_upto == upto_message
            && requested_title == scope_title(&tx, conversation)?
        {
            if let Some((answer_seq, answer_text)) = latest_user
                && answer_seq > upto_message
                && is_scope_confirmation_text(&answer_text, &question.id)
                && is_latest_user_decision(&tx, conversation, &question.id)?
                && !self.decision_answered_before(
                    &tx,
                    conversation,
                    &question.id,
                    upto_message,
                    answer_seq,
                )?
                && confirm_and_promote_interview(
                    &tx,
                    conversation,
                    &question.id,
                    &requested_title,
                    &summary,
                    upto_message,
                    answer_seq,
                )?
            {
                tx.commit()?;
                return Ok(true);
            }
            return Ok(false);
        }

        if upto_message < latest_user_seq {
            return Ok(false);
        }

        request_scope_confirmation(&tx, conversation, &summary, upto_message)?;
        tx.commit()?;
        Ok(false)
    }
}

impl Store {
    pub(super) fn record_scope_confirmation_answer(
        &self,
        tx: &rusqlite::Transaction<'_>,
        conversation: &str,
        text: &str,
        seq: u64,
    ) -> Result<()> {
        let Some((question, summary, upto_message, title)) =
            latest_scope_confirmation(tx, conversation)?
        else {
            return Ok(());
        };
        if !is_scope_confirmation_text(text, &question.id) {
            return Ok(());
        }
        let current = current_interview(tx, conversation)?;
        if current.as_ref() != Some(&(summary.clone(), upto_message))
            || summary.trim().is_empty()
            || title != scope_title(tx, conversation)?
            || !is_latest_user_decision(tx, conversation, &question.id)?
            || self.decision_answered_before(tx, conversation, &question.id, upto_message, seq)?
        {
            return Ok(());
        }
        confirm_and_promote_interview(
            tx,
            conversation,
            &question.id,
            &title,
            &summary,
            upto_message,
            seq,
        )?;
        Ok(())
    }

    fn decision_answered_before(
        &self,
        tx: &rusqlite::Transaction<'_>,
        conversation: &str,
        question_id: &str,
        after_seq: u64,
        before_seq: u64,
    ) -> Result<bool> {
        let answer_prefix = format!("Interview answer ({question_id})\n");
        let mut statement = tx.prepare(
            "SELECT text FROM messages WHERE conversation_id=?1 AND author='user' AND seq>?2 AND seq<?3 ORDER BY seq",
        )?;
        let rows = statement.query_map(
            params![conversation, after_seq as i64, before_seq as i64],
            |row| self.content.sql_text(row, 0),
        )?;
        for text in rows {
            if text?.starts_with(&answer_prefix) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn is_scope_confirmation_text(text: &str, question_id: &str) -> bool {
    let answer_prefix = format!("Interview answer ({question_id})\n");
    text.strip_prefix(&answer_prefix)
        .and_then(|answer| {
            answer
                .lines()
                .find_map(|line| line.strip_prefix("Answer: "))
        })
        .is_some_and(|selection| selection.trim().eq_ignore_ascii_case("Confirm scope"))
}

fn is_latest_user_decision(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    question_id: &str,
) -> Result<bool> {
    let latest: Option<String> = tx
        .query_row(
            "SELECT json_extract(payload,'$.id') FROM events WHERE conversation_id=?1 AND kind='user_decision_requested' ORDER BY seq DESC LIMIT 1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    Ok(latest.as_deref() == Some(question_id))
}

fn confirm_and_promote_interview(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    question_id: &str,
    title: &str,
    summary: &str,
    upto_message: u64,
    answer_seq: u64,
) -> Result<bool> {
    tx.execute(
        "UPDATE session_workflow SET upto_message=?2 WHERE conversation_id=?1 AND phase='interview' AND summary=?3 AND upto_message=?4",
        params![conversation, answer_seq as i64, summary, upto_message as i64],
    )?;
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'workflow',?2,?3)",
        params![
            conversation,
            serde_json::json!({"phase":"interview","summary":summary,"upto_message":answer_seq})
                .to_string(),
            now_ms()
        ],
    )?;
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'scope_confirmed',?2,?3)",
        params![conversation,serde_json::json!({"question_id":question_id,"title":title,"summary":summary,"upto_message":answer_seq,"answer_message":answer_seq}).to_string(),now_ms()],
    )?;
    if promote_current_interview(tx, conversation)? {
        queue_planning_message(tx, conversation)?;
        return Ok(true);
    }
    Ok(false)
}

fn current_interview(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
) -> Result<Option<(String, u64)>> {
    Ok(tx
        .query_row(
            "SELECT summary,upto_message FROM session_workflow WHERE conversation_id=?1 AND phase='interview'",
            [conversation],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)),
        )
        .optional()?)
}

fn latest_scope_confirmation(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
) -> Result<Option<(crate::lean::interview::Question, String, u64, String)>> {
    let payload: Option<String> = tx
        .query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='scope_confirmation_requested' ORDER BY seq DESC LIMIT 1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    payload
        .map(|payload| {
            let value: serde_json::Value = serde_json::from_str(&payload)?;
            Ok((
                serde_json::from_value(value["question"].clone())?,
                value["summary"].as_str().unwrap_or_default().to_owned(),
                value["upto_message"].as_u64().unwrap_or_default(),
                value["title"].as_str().unwrap_or_default().to_owned(),
            ))
        })
        .transpose()
}

fn scope_is_confirmed(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    summary: &str,
    upto_message: u64,
) -> Result<bool> {
    let payload: Option<String> = tx
        .query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='scope_confirmed' ORDER BY seq DESC LIMIT 1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    let Some(payload) = payload else {
        return Ok(false);
    };
    let payload: serde_json::Value = serde_json::from_str(&payload)?;
    let latest_user: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq),0) FROM messages WHERE conversation_id=?1 AND author='user'",
        [conversation],
        |row| row.get(0),
    )?;
    Ok(
        payload["title"].as_str().unwrap_or_default() == scope_title(tx, conversation)?
            && payload["summary"] == summary
            && payload["upto_message"].as_u64() == Some(upto_message)
            && payload["answer_message"].as_i64() == Some(latest_user)
            && !summary.trim().is_empty(),
    )
}

fn scope_title(tx: &rusqlite::Transaction<'_>, conversation: &str) -> Result<String> {
    Ok(tx
        .query_row(
            "SELECT title FROM session_titles WHERE conversation=?1",
            [conversation],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

fn request_scope_confirmation(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    summary: &str,
    upto_message: u64,
) -> Result<()> {
    let title = scope_title(tx, conversation)?;
    let question = crate::lean::interview::Question {
        id: format!("scope-confirmation-{}", crate::id()),
        context: format!(
            "Title: {title}\nPlanning must use the scope and acceptance criteria in this summary."
        ),
        question: "Do you confirm this scope so planning can begin?".into(),
        options: vec![
            crate::lean::interview::Choice {
                label: "Confirm scope".into(),
                description: "Proceed to planning with this summary.".into(),
            },
            crate::lean::interview::Choice {
                label: "Request changes".into(),
                description: "Keep the interview open so you can clarify the scope.".into(),
            },
        ],
    };
    Store::write_user_decision(tx, conversation, &question)?;
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'scope_confirmation_requested',?2,?3)",
        params![conversation,serde_json::json!({"question":question,"title":title,"summary":summary,"upto_message":upto_message}).to_string(),now_ms()],
    )?;
    Ok(())
}

fn promote_current_interview(tx: &rusqlite::Transaction<'_>, conversation: &str) -> Result<bool> {
    let changed = tx.execute(
        "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1 AND phase='interview' AND summary<>'' AND EXISTS(
             SELECT 1 FROM events e WHERE e.conversation_id=?1 AND e.kind='scope_confirmed'
               AND json_extract(e.payload,'$.summary')=session_workflow.summary
               AND coalesce(json_extract(e.payload,'$.title'),'')=coalesce((SELECT title FROM session_titles WHERE conversation=?1),'')
               AND json_extract(e.payload,'$.upto_message')=session_workflow.upto_message
               AND json_extract(e.payload,'$.answer_message')=(SELECT COALESCE(MAX(seq),0) FROM messages WHERE conversation_id=?1 AND author='user'))",
        [conversation],
    )?;
    Ok(changed == 1)
}

fn queue_planning_message(tx: &rusqlite::Transaction<'_>, conversation: &str) -> Result<()> {
    let text = "Interview complete. Prepare the plan from the collected requirements for review. After successful review, present the plan for the user's explicit acceptance before implementation starts.";
    tx.execute(
        "INSERT INTO messages(conversation_id,author,text,created_ms) VALUES(?1,'runtime',?2,?3)",
        params![conversation, text, now_ms()],
    )?;
    let seq = tx.last_insert_rowid();
    record_event(
        tx,
        conversation,
        "workflow",
        serde_json::json!({"phase":"planning"}),
    )?;
    record_event(
        tx,
        conversation,
        "message",
        serde_json::json!({"seq":seq,"author":"runtime","text":text,"internal":true}),
    )?;
    record_event(
        tx,
        conversation,
        "planning_progress",
        serde_json::json!({"text":"Working on the plan draft"}),
    )
}

/// Every conversation begins in its interview; planning follows from it.
pub(super) fn begin_interview(tx: &rusqlite::Transaction<'_>, conversation: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO session_workflow(conversation_id,phase) VALUES(?1,'interview')",
        [conversation],
    )?;
    record_event(
        tx,
        conversation,
        "workflow",
        serde_json::json!({"phase":"interview","summary":"","interview_entry":true}),
    )
}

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
    pub payload: serde_json::Value,
}

const REFRAMING_FIELDS: [&str; 5] = [
    "expert_contrast",
    "rawest_material",
    "methods_and_tools",
    "independent_evidence",
    "reframed_request",
];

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
        result: &crate::lean::turn_result::TurnResult,
    ) -> Result<bool> {
        result.validate_reframing()?;
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let mut written = Vec::new();
        let outcome = (|| -> Result<bool> {
            let tx = db.transaction()?;
            let Some(boundary) = reframing_boundary(self, &tx, conversation, turn)? else {
                return Err(crate::Error::Invalid(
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
                crate::require(*previous == encoded, "turn already has a different result")?;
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
                crate::require(
                    reframing_fields(&payload)? == reframing_fields_of(result),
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
            let mut payload = serde_json::json!({
                "version": 1,
                "entry_seq": boundary.entry_seq,
                "source_seq": boundary.source_seq,
                "source_boundary": boundary.source_boundary,
                "source_message_seqs": boundary.source_message_seqs,
                "origin_turn": turn,
                "origin_role": role,
                "conversation_id": conversation,
            });
            for (field, value) in REFRAMING_FIELDS.iter().zip(reframing_fields_of(result)) {
                let encoded_value = self.content.encode(&value)?;
                written.push(crate::lean::content::Content::reference(&encoded_value)?);
                payload[*field] = encoded_value.into();
            }
            let source_rows =
                source_message_rows(&tx, conversation, &boundary.source_message_seqs)?;
            let primary = source_rows
                .iter()
                .find(|(seq, _)| *seq == boundary.source_seq)
                .ok_or_else(|| {
                    crate::Error::Invalid("reframing source message is missing".into())
                })?;
            payload["source_text"] = primary.1.clone().into();
            let mut source_messages = Vec::new();
            for (seq, stored) in source_rows {
                let mut statement = tx.prepare("SELECT image_id,mime_type,bytes,name FROM message_images WHERE message_seq=?1 ORDER BY image_id")?;
                let images = statement.query_map([seq as i64], |row| {
                    Ok(serde_json::json!({"image_id":row.get::<_,String>(0)?,"mime_type":row.get::<_,String>(1)?,"bytes":row.get::<_,i64>(2)?,"name":row.get::<_,String>(3)?}))
                })?.collect::<std::result::Result<Vec<_>, _>>()?;
                source_messages.push(serde_json::json!({"seq":seq,"text":stored,"images":images}));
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
                    .ok_or_else(|| crate::Error::Invalid("pending reframing record missing".into()))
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
        crate::require(
            owner == conversation
                && matches!(role.as_str(), "orchestrator" | "comment-orchestrator")
                && status == "running",
            "fresh reframing handoff requires a running orchestrator turn in this conversation",
        )?;
        crate::require(
            !session.trim().is_empty(),
            "reframing handoff session is required",
        )?;
        if let Some(bound_session) = bound_session {
            crate::require(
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
            crate::require(
                context_session == session,
                "reframing handoff session does not match the turn context",
            )?;
        }
        let (state, origin_turn, origin_rowid, origin_session): (String, String, i64, Option<String>) = tx.query_row(
            "SELECT h.state,t.id,t.rowid,t.session_id FROM interview_reframings h JOIN turns t ON t.id=h.origin_turn WHERE h.entry_seq=?1 AND h.conversation_id=?2",
            params![entry_seq as i64, conversation],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        crate::require(
            turn != origin_turn && rowid > origin_rowid,
            "reframing handoff requires a fresh later turn",
        )?;
        crate::require(
            origin_session.as_deref() != Some(session),
            "reframing handoff requires a session other than the one that reframed",
        )?;
        if state == "completed" {
            return Err(crate::Error::Invalid(
                "reframing handoff is already completed".into(),
            ));
        }
        if state == "claimed" {
            let (bound_turn, bound_session, abandoned): (String, String, bool) = tx.query_row(
                "SELECT h.claimed_turn,h.claimed_session,t.status<>'running' FROM interview_reframings h JOIN turns t ON t.id=h.claimed_turn WHERE h.entry_seq=?1",
                [entry_seq as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if bound_turn == turn && bound_session == session {
                return Ok("claimed".into());
            }
            crate::require(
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
        crate::require(
            owner == conversation && !session.trim().is_empty(),
            "reframing handoff turn/session does not belong to this conversation",
        )?;
        let (state, claimed_turn, claimed_session, completed_turn, completed_session): (String, Option<String>, Option<String>, Option<String>, Option<String>) = tx.query_row(
            "SELECT state,claimed_turn,claimed_session,completed_turn,completed_session FROM interview_reframings WHERE entry_seq=?1 AND conversation_id=?2",
            params![entry_seq as i64, conversation], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if state == "completed" {
            crate::require(
                completed_turn.as_deref() == Some(turn)
                    && completed_session.as_deref() == Some(session),
                "reframing handoff was completed by a different turn/session",
            )?;
            return Ok(());
        }
        crate::require(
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
fn retire_claimed_reframing(tx: &rusqlite::Transaction<'_>, conversation: &str) -> Result<()> {
    tx.execute(
        "UPDATE interview_reframings SET state='completed',completed_turn=claimed_turn,completed_session=claimed_session,updated_ms=?2 WHERE conversation_id=?1 AND state='claimed'",
        params![conversation, now_ms()],
    )?;
    Ok(())
}

/// The original messages as stored; a content reference stays a reference.
fn source_message_rows(
    tx: &rusqlite::Transaction<'_>,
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
            .ok_or_else(|| crate::Error::Invalid("reframing source message is missing".into()))?;
        rows.push((*seq, stored));
    }
    Ok(rows)
}

fn reframing_fields_of(result: &crate::lean::turn_result::TurnResult) -> Vec<String> {
    match result {
        crate::lean::turn_result::TurnResult::Reframing {
            expert_contrast,
            rawest_material,
            methods_and_tools,
            independent_evidence,
            reframed_request,
        } => vec![
            expert_contrast.clone(),
            rawest_material.clone(),
            methods_and_tools.clone(),
            independent_evidence.clone(),
            reframed_request.clone(),
        ],
        _ => Vec::new(),
    }
}

fn reframing_fields(payload: &serde_json::Value) -> Result<Vec<String>> {
    REFRAMING_FIELDS
        .iter()
        .map(|field| {
            payload[field]
                .as_str()
                .map(str::to_owned)
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    crate::Error::Invalid(format!("{field}: recorded reframing field is missing"))
                })
        })
        .collect()
}

fn reframing_record(
    store: &Store,
    db: &rusqlite::Connection,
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
                    payload: serde_json::Value::Null,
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
fn interview_entry(
    db: &rusqlite::Connection,
    conversation: &str,
) -> Result<Option<InterviewEntry>> {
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
        let payload: serde_json::Value = serde_json::from_str(&encoded)?;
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
    db: &rusqlite::Connection,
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
    !text.starts_with(crate::lean::COMMENT_PREFIX)
        && !text.starts_with("Interview answer (")
        && !text.starts_with("__runtime_preflight ")
}

fn record_event(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    kind: &str,
    payload: serde_json::Value,
) -> Result<()> {
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,?2,?3,?4)",
        params![conversation, kind, payload.to_string(), now_ms()],
    )?;
    Ok(())
}
