//! Durable interview checkpoint. Every conversation starts in its interview.
use super::session_agents::{answered_agents, choose_agents, suggest_agents, suggested_agents};
use super::setup_and_conversations::insert_message;
use super::{Store, now_ms, suggested_set};
use crate::lean::PLANNER_DECISION_PREFIX;
use crate::lean::tasks::SuggestedAgent;
use crate::{Result, require};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use serde_json::json;

#[path = "workflow/reframing.rs"]
mod reframing;
pub use reframing::InterviewReframingRecord;
use reframing::retire_claimed_reframing;
#[cfg(test)]
#[path = "workflow/tests.rs"]
mod tests;

#[derive(Debug, Serialize)]
pub struct Workflow {
    pub phase: String,
    pub summary: String,
    pub upto_message: u64,
}

/// What an interview found out.
pub(in crate::lean) struct Requirements<'a> {
    pub summary: &'a str,
    /// Empty when the summary has to give one.
    pub title: &'a str,
    pub agents: &'a [SuggestedAgent],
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

    /// Whether some goal of this conversation was finalized on its branch.
    pub(in crate::lean) fn has_finished_goal(&self, conversation: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='session_completed')",
            [conversation],
            |row| row.get(0),
        )?)
    }

    /// Execution decisions are independent of worker questions and workflow approval.
    pub fn ask_user_decision(
        &self,
        conversation: &str,
        question: &crate::lean::interview::Question,
    ) -> Result<()> {
        self.transaction(|tx| Self::write_user_decision(tx, conversation, question))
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
    /// the interface no longer shows either, and so does the start of a fix.
    /// `None` when none was asked since.
    pub(in crate::lean) fn latest_user_decision(
        &self,
        conversation: &str,
    ) -> Result<Option<crate::lean::interview::Question>> {
        let latest: Option<String> = self
            .db()
            .query_row(
                "SELECT payload FROM events WHERE conversation_id=?1 AND kind='user_decision_requested'
                   AND seq>COALESCE((SELECT MAX(started) FROM code_review_fixes WHERE conversation_id=?1),0)
                 ORDER BY seq DESC LIMIT 1",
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
        self.transaction(|tx| {
            let changed = tx.execute(
                "UPDATE session_workflow SET summary='' WHERE conversation_id=?1 AND phase='interview'",
                [conversation],
            )?;
            require(changed == 1, "session is not in interview")?;
            tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'interview_question',?2,?3)", params![conversation,serde_json::to_string(question)?,now_ms()])?;
            retire_claimed_reframing(tx, conversation)
        })
    }

    pub fn interview_summary(&self, conversation: &str, summary: &str, upto: u64) -> Result<()> {
        let requirements = Requirements {
            summary,
            title: "",
            agents: &[],
        };
        self.record_requirements(conversation, &requirements, upto)
    }

    pub(in crate::lean) fn record_requirements(
        &self,
        conversation: &str,
        requirements: &Requirements<'_>,
        upto: u64,
    ) -> Result<()> {
        let Requirements {
            summary,
            title,
            agents,
        } = *requirements;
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
        suggest_agents(&tx, conversation, agents)?;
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
                && confirms_scope(&answer_text, &question.id)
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
                choose_answered_agents(&tx, conversation, &answer_text)?;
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
        if !confirms_scope(text, &question.id) {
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
        if confirm_and_promote_interview(
            tx,
            conversation,
            &question.id,
            &title,
            &summary,
            upto_message,
            seq,
        )? {
            choose_answered_agents(tx, conversation, text)?;
        }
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

/// Whether the text of an answer confirms the scope that `question_id` asks about.
pub(in crate::lean) fn confirms_scope(text: &str, question_id: &str) -> bool {
    let answer_prefix = format!("Interview answer ({question_id})\n");
    text.strip_prefix(&answer_prefix)
        .and_then(|answer| {
            answer
                .lines()
                .find_map(|line| line.strip_prefix("Answer: "))
        })
        .is_some_and(|selection| selection.trim().eq_ignore_ascii_case("Confirm scope"))
}

/// The user confirms a scope and its agents in one answer. An answer without
/// agents leaves the suggested ones.
fn choose_answered_agents(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    answer: &str,
) -> Result<()> {
    answered_agents(answer)?.map_or(Ok(()), |agents| choose_agents(tx, conversation, agents))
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

/// Enters planning without an interview, whatever the session did before: asking
/// for the work with `request` confirmed `summary`. The planner, the plan review
/// and the user's approval follow as after an interview.
pub(super) fn begin_planning(
    tx: &Transaction<'_>,
    conversation: &str,
    summary: &str,
    request: &str,
) -> Result<()> {
    let seq = insert_message(tx, conversation, "user", request)?;
    tx.execute(
        "INSERT INTO session_workflow(conversation_id,phase,summary,upto_message) VALUES(?1,'planning',?2,?3)
         ON CONFLICT(conversation_id) DO UPDATE SET
           phase=excluded.phase,summary=excluded.summary,upto_message=excluded.upto_message",
        params![conversation, summary, seq as i64],
    )?;
    record_event(tx, conversation, "workflow", json!({"phase":"planning"}))?;
    record_drafting(tx, conversation)
}

fn record_drafting(tx: &Transaction<'_>, conversation: &str) -> Result<()> {
    record_event(
        tx,
        conversation,
        "planning_progress",
        json!({"text":"Working on the plan draft"}),
    )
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
    let agents = suggested_agents(tx, conversation)?;
    let titles = suggested_set(&agents).titles();
    let question = crate::lean::interview::Question {
        id: format!("scope-confirmation-{}", crate::id()),
        context: format!(
            "Title: {title}\nAgents: {titles}\nPlanning must use the scope and acceptance criteria in this summary."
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
        params![conversation,serde_json::json!({"question":question,"title":title,"summary":summary,"upto_message":upto_message,"agents":agents}).to_string(),now_ms()],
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
    record_drafting(tx, conversation)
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
