//! Daemon-wide attention snapshot: one SQLite read transaction over
//! normalized rows and the relevant events. No writes and no nested `Store`
//! locking: the connection is held for the whole snapshot and the watermark
//! comes from the same read view, so a resolution racing capture can never
//! push the watermark past the evidence used.

use super::*;
use crate::lean::interview::Question;
use crate::lean::{
    AUDITOR, AttentionFailure, AttentionItem, AttentionKind, AttentionSnapshot,
    ORCHESTRATION_ROLES, PLAN_REVIEWER, PLANNER, PLANNER_BLOCKER, tasks::status,
};
use rusqlite::{Transaction, params};

/// The `events.seq` and time at which an item became actionable.
#[derive(Clone, Copy)]
struct Arrival {
    seq: u64,
    ms: i64,
}

struct StoppedTask {
    id: String,
    title: String,
    status: String,
    round: u32,
    generation: i64,
    reason: Option<String>,
    created_ms: i64,
}

struct LastTurn {
    id: String,
    role: String,
    status: String,
    error: Option<String>,
    plan: Option<String>,
    ended_ms: i64,
}

/// What every item of one conversation shares.
struct Scope<'a> {
    db: &'a Transaction<'a>,
    conversation: &'a Conversation,
    label: String,
}

impl Scope<'_> {
    fn item(
        &self,
        kind: AttentionKind,
        identity: String,
        at: Arrival,
        title: String,
        status: &str,
    ) -> AttentionItem {
        AttentionItem {
            conversation: self.conversation.id.clone(),
            project: self.conversation.project.clone(),
            label: self.label.clone(),
            plan: None,
            task: None,
            role: None,
            kind,
            subtype: None,
            identity,
            arrival_seq: at.seq,
            created_ms: at.ms,
            title,
            status: status.into(),
            reason: None,
        }
    }

    /// The blocker the planner posted on ending `turn`, if it posted one.
    fn planner_blocker(&self, turn: &LastTurn) -> Result<Option<(Arrival, String)>> {
        let (ended, _) = turn_end(self, turn)?;
        Ok(self
            .db
            .query_row(
                "SELECT seq,created_ms,payload FROM events
                 WHERE conversation_id=?1 AND kind='message' AND seq>?2 AND created_ms>=?3
                   AND json_extract(payload,'$.author')=?4
                 ORDER BY seq DESC LIMIT 1",
                params![
                    self.conversation.id,
                    ended.seq as i64,
                    turn.ended_ms,
                    PLANNER_BLOCKER
                ],
                |row| {
                    let at = Arrival {
                        seq: row.get::<_, i64>(0)? as u64,
                        ms: row.get(1)?,
                    };
                    Ok((at, row.get::<_, String>(2)?))
                },
            )
            .optional()?)
    }
}

impl Store {
    /// Read-only snapshot of every conversation in this database, naming
    /// those it could not read. Liveness in memory is the caller's to apply.
    pub(in crate::lean) fn attention_snapshot(&self) -> Result<AttentionSnapshot> {
        let mut connection = self.db();
        let db = connection.transaction()?;
        let conversations = db
            .prepare("SELECT id,project,created_ms FROM conversations ORDER BY created_ms,id")?
            .query_map([], |row| {
                Ok(Conversation {
                    id: row.get(0)?,
                    project: row.get(1)?,
                    created_ms: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut items = Vec::new();
        let mut failures = Vec::new();
        for conversation in &conversations {
            let (label, read) = match self.attention_label(&db, &conversation.id) {
                Ok(label) => {
                    let scope = Scope {
                        db: &db,
                        conversation,
                        label,
                    };
                    let read = self.conversation_attention(&scope);
                    (Some(scope.label), read)
                }
                Err(error) => (None, Err(error)),
            };
            match read {
                Ok(found) => items.extend(found),
                Err(error) if is_record_failure(&error) => failures.push(AttentionFailure {
                    conversation: conversation.id.clone(),
                    project: conversation.project.clone(),
                    label,
                    error: error.to_string(),
                }),
                Err(error) => return Err(error),
            }
        }
        // The last sequence ever assigned: deleting a conversation removes
        // its events but never moves this back.
        let watermark: i64 = db.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='events'),0)",
            [],
            |row| row.get(0),
        )?;
        items.sort_by(|a, b| a.arrival_order().cmp(&b.arrival_order()));
        Ok(AttentionSnapshot {
            items,
            watermark: watermark.max(0) as u64,
            complete: failures.is_empty(),
            failures,
        })
    }

    fn conversation_attention(&self, scope: &Scope<'_>) -> Result<Vec<AttentionItem>> {
        let mut items = Vec::new();
        attention_approvals(scope, &mut items)?;
        let plan = latest_plan_id(scope)?;
        attention_agent_questions(scope, plan.as_deref(), &mut items)?;
        self.attention_question(scope, &mut items)?;
        self.attention_completion(scope, &mut items)?;
        let paused: bool = scope.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pauses WHERE conversation_id=?1)",
            [&scope.conversation.id],
            |row| row.get(0),
        )?;
        if !paused {
            if let Some(plan) = &plan {
                attention_tasks(scope, plan, &mut items)?;
            }
            self.attention_sessions(scope, plan.as_deref(), &mut items)?;
        }
        Ok(items)
    }

    fn attention_label(&self, db: &Connection, id: &str) -> Result<String> {
        let title: Option<String> = db
            .query_row(
                "SELECT title FROM session_titles WHERE conversation=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
            return Ok(title);
        }
        let first = db
            .query_row(
                "SELECT text FROM messages WHERE conversation_id=?1 AND author='user' ORDER BY seq LIMIT 1",
                [id],
                |row| self.content.sql_text(row, 0),
            )
            .optional()?;
        Ok(first
            .and_then(|text| text.lines().next().map(|line| line.trim().to_owned()))
            .filter(|line| !line.is_empty())
            .unwrap_or_else(|| "Untitled conversation".to_owned()))
    }

    /// The one open question, projected from its events by the same rules as
    /// the dock: the newest question holds the slot until its answer is sent
    /// or, for an interview question, the workflow leaves the interview. Free
    /// text answers nothing.
    fn attention_question(&self, scope: &Scope<'_>, items: &mut Vec<AttentionItem>) -> Result<()> {
        let asked: Option<i64> = scope.db.query_row(
            "SELECT MAX(seq) FROM events WHERE conversation_id=?1
             AND kind IN ('user_decision_requested','interview_question')",
            [&scope.conversation.id],
            |row| row.get(0),
        )?;
        let Some(asked) = asked else {
            return Ok(());
        };
        let mut statement = scope.db.prepare(
            "SELECT seq,kind,payload,created_ms FROM events
             WHERE conversation_id=?1 AND seq>=?2
               AND (kind IN ('user_decision_requested','interview_question',
                             'scope_confirmation_requested','workflow')
                 OR (kind='message' AND json_extract(payload,'$.author')='user'
                     AND COALESCE(json_type(payload,'$.internal'),'null')<>'true'))
             ORDER BY seq",
        )?;
        let mut rows = statement.query(params![scope.conversation.id, asked])?;
        let mut open: Option<(AttentionKind, Arrival, Question)> = None;
        while let Some(row) = rows.next()? {
            let at = Arrival {
                seq: row.get::<_, i64>(0)? as u64,
                ms: row.get(3)?,
            };
            let kind: String = row.get(1)?;
            let payload = self.hydrate_event_payload(&kind, &row.get::<_, String>(2)?)?;
            match kind.as_str() {
                "user_decision_requested" => {
                    open = serde_json::from_value(payload)
                        .ok()
                        .map(|question| (AttentionKind::UserDecision, at, question));
                }
                "interview_question" => {
                    if let Ok(question) = serde_json::from_value::<Question>(payload)
                        && (2..=6).contains(&question.options.len())
                    {
                        open = Some((AttentionKind::InterviewQuestion, at, question));
                    }
                }
                "scope_confirmation_requested" => {
                    if let Some((kind, _, question)) = &mut open
                        && payload["question"]["id"] == question.id.as_str()
                    {
                        *kind = AttentionKind::ScopeConfirmation;
                    }
                }
                "workflow" => {
                    if payload["phase"] != "interview" {
                        open.take_if(|(kind, ..)| *kind == AttentionKind::InterviewQuestion);
                    }
                }
                _ => {
                    let text = payload["text"].as_str().unwrap_or_default();
                    open.take_if(|(_, _, question)| {
                        text.starts_with(&format!("Interview answer ({})\n", question.id))
                    });
                }
            }
        }
        if let Some((kind, at, question)) = open {
            let identity = format!("question:{}:{}", question.id, at.seq);
            let mut item = scope.item(kind, identity, at, question.question, "awaiting_answer");
            item.subtype = Some(question.id);
            items.push(item);
        }
        Ok(())
    }

    /// The completion card while the daemon would still admit an action on it.
    fn attention_completion(
        &self,
        scope: &Scope<'_>,
        items: &mut Vec<AttentionItem>,
    ) -> Result<()> {
        let latest = scope
            .db
            .query_row(
                "SELECT seq,plan_id,payload,created_ms FROM events
                 WHERE conversation_id=?1 AND kind='session_completed' ORDER BY seq DESC LIMIT 1",
                [&scope.conversation.id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((seq, plan, payload, ms)) = latest else {
            return Ok(());
        };
        match self.require_active_completion(scope.db, &scope.conversation.id, seq) {
            Ok(()) => {}
            Err(Error::Invalid(_)) => return Ok(()),
            Err(error) => return Err(error),
        }
        let payload: Value = serde_json::from_str(&payload)?;
        let summary = payload["summary"].as_str().unwrap_or("Session completed");
        let mut item = scope.item(
            AttentionKind::SessionCompletion,
            format!("completion:{seq}"),
            Arrival {
                seq: seq as u64,
                ms,
            },
            summary.to_owned(),
            status::APPROVED,
        );
        item.plan = plan;
        items.push(item);
        Ok(())
    }
}

fn is_record_failure(error: &Error) -> bool {
    match error {
        Error::Io(_) | Error::Json(_) | Error::Invalid(_) => true,
        Error::Cancelled => false,
        Error::Sql(error) => match error {
            rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::Utf8Error(..) => true,
            rusqlite::Error::SqliteFailure(_, Some(message)) => message == "malformed JSON",
            _ => false,
        },
    }
}

/// Open approvals the user owns, placed where the dock places them: at the
/// request, or at the escalation that handed it over.
fn attention_approvals(scope: &Scope<'_>, items: &mut Vec<AttentionItem>) -> Result<()> {
    let mut statement = scope.db.prepare(
        "SELECT a.id,a.role,a.kind,a.summary,e.seq,e.created_ms
         FROM approvals a JOIN events e ON e.conversation_id=a.conversation_id
           AND ((e.kind='approval_escalated')
             OR (e.kind='approval_requested' AND json_extract(e.payload,'$.decider')<>'orchestrator'))
           AND json_extract(e.payload,'$.request')=a.id
         WHERE a.conversation_id=?1 AND a.state='open' AND a.decider='user'
         ORDER BY e.seq",
    )?;
    let mut rows = statement.query([&scope.conversation.id])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let at = Arrival {
            seq: row.get::<_, i64>(4)? as u64,
            ms: row.get(5)?,
        };
        let mut item = scope.item(
            AttentionKind::Approval,
            format!("approval:{id}"),
            at,
            row.get(3)?,
            "open",
        );
        item.role = Some(row.get(1)?);
        item.subtype = Some(row.get(2)?);
        items.push(item);
    }
    Ok(())
}

/// Task agents' questions the orchestrator handed to the user. A question
/// deferred before its event existed has no arrival sequence.
fn attention_agent_questions(
    scope: &Scope<'_>,
    latest: Option<&str>,
    items: &mut Vec<AttentionItem>,
) -> Result<()> {
    let mut statement = scope.db.prepare(
        "SELECT q.id,q.question,q.answer,old.role,k.id,k.plan_id,old.started_ms,e.seq,e.created_ms
         FROM agent_questions q
         JOIN turns old ON old.id=q.turn_id
         LEFT JOIN turn_scopes s ON s.turn_id=q.turn_id
         LEFT JOIN tasks k ON k.id=s.task_id
         LEFT JOIN events e ON e.seq=(SELECT MAX(seq) FROM events
             WHERE conversation_id=q.conversation_id AND kind='agent_question_deferred'
               AND json_extract(payload,'$.request')=q.id)
         WHERE q.conversation_id=?1 AND q.state='awaiting_user'
           AND COALESCE(k.status,'') NOT IN ('approved','cancelled','skipped','superseded')
         ORDER BY q.rowid",
    )?;
    let mut rows = statement.query([&scope.conversation.id])?;
    while let Some(row) = rows.next()? {
        let plan: Option<String> = row.get(5)?;
        if plan.is_some() && plan.as_deref() != latest {
            continue;
        }
        let id: String = row.get(0)?;
        let at = Arrival {
            seq: row.get::<_, Option<i64>>(7)?.unwrap_or_default() as u64,
            ms: row.get::<_, Option<i64>>(8)?.unwrap_or(row.get(6)?),
        };
        let mut item = scope.item(
            AttentionKind::AgentQuestion,
            format!("agent-question:{id}"),
            at,
            row.get(1)?,
            "awaiting_user",
        );
        item.reason = row.get(2)?;
        item.role = Some(row.get(3)?);
        item.task = row.get(4)?;
        item.plan = plan;
        item.subtype = Some(id);
        items.push(item);
    }
    Ok(())
}

fn latest_plan_id(scope: &Scope<'_>) -> Result<Option<String>> {
    Ok(scope
        .db
        .query_row(
            "SELECT plan_id FROM tasks WHERE conversation_id=?1
             ORDER BY created_ms DESC, rowid DESC LIMIT 1",
            [&scope.conversation.id],
            |row| row.get(0),
        )
        .optional()?)
}

fn stopped_tasks(scope: &Scope<'_>, plan: &str) -> Result<Vec<StoppedTask>> {
    let mut statement = scope.db.prepare(
        "SELECT id,spec,status,round,
                COALESCE((SELECT generation FROM task_inputs WHERE task_id=tasks.id),0),
                feedback,created_ms
         FROM tasks WHERE conversation_id=?1 AND plan_id=?2
           AND status IN ('failed','needs_user','coordinating','waiting','queued')
         ORDER BY position",
    )?;
    let mut rows = statement.query(params![scope.conversation.id, plan])?;
    let mut tasks = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let spec: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let feedback: Option<Value> = row
            .get::<_, Option<String>>(5)?
            .map(|text| serde_json::from_str(&text))
            .transpose()?;
        let reason = feedback.as_ref().and_then(|feedback| {
            let reason = feedback
                .get("current_reason")
                .or_else(|| feedback.get("reason"));
            reason.and_then(Value::as_str).map(str::to_owned)
        });
        tasks.push(StoppedTask {
            title: spec["title"]
                .as_str()
                .or_else(|| spec["id"].as_str())
                .unwrap_or(&id)
                .to_owned(),
            id,
            status: row.get(2)?,
            round: row.get(3)?,
            generation: row.get(4)?,
            reason,
            created_ms: row.get(6)?,
        });
    }
    Ok(tasks)
}

fn attention_tasks(scope: &Scope<'_>, plan: &str, items: &mut Vec<AttentionItem>) -> Result<()> {
    // A coordination wait is normal while other work of the session runs.
    let working: bool = scope.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE conversation_id=?1 AND status IN ('running','parked'))
             OR EXISTS(SELECT 1 FROM tasks WHERE conversation_id=?1 AND plan_id=?2
                       AND status IN ('working','reviewing'))",
        params![scope.conversation.id, plan],
        |row| row.get(0),
    )?;
    for task in stopped_tasks(scope, plan)? {
        let found = match task.status.as_str() {
            status::QUEUED => interrupted_task(scope, plan, &task)?,
            status::COORDINATING if working => None,
            status::WAITING if !status::holds_stop(&task.status, task.reason.as_deref()) => None,
            _ => Some(stopped_task(scope, plan, &task)?),
        };
        if let Some(mut item) = found {
            item.plan = Some(plan.to_owned());
            item.task = Some(task.id);
            items.push(item);
        }
    }
    Ok(())
}

fn stopped_task(scope: &Scope<'_>, plan: &str, task: &StoppedTask) -> Result<AttentionItem> {
    let occurrence = task_occurrence(scope, plan, task)?;
    let key = format!("{plan}:{}:{}:{}", task.id, task.round, task.generation);
    let (identity, at, event_reason) = match occurrence {
        Some((at, reason)) => (format!("task:{key}:{}", at.seq), at, reason),
        None => {
            let at = Arrival {
                seq: 0,
                ms: task.created_ms,
            };
            (format!("legacy-task:{key}"), at, None)
        }
    };
    let mut item = scope.item(
        AttentionKind::TaskStop,
        identity,
        at,
        task.title.clone(),
        &task.status,
    );
    item.subtype = Some(task.status.clone());
    item.reason = task.reason.clone().or(event_reason);
    Ok(item)
}

/// The event that entered the current continuous stop. Repeat announcements
/// never move it. Events written before `stop_entry` existed count as one
/// entry per unbroken run of stopped statuses.
fn task_occurrence(
    scope: &Scope<'_>,
    plan: &str,
    task: &StoppedTask,
) -> Result<Option<(Arrival, Option<String>)>> {
    let mut statement = scope.db.prepare(
        "SELECT seq,created_ms,payload FROM events
         WHERE conversation_id=?1 AND plan_id=?2 AND kind='task'
           AND json_extract(payload,'$.task')=?3 ORDER BY seq",
    )?;
    let mut rows = statement.query(params![scope.conversation.id, plan, task.id])?;
    let mut occurrence = None;
    while let Some(row) = rows.next()? {
        let payload: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let reason = payload["feedback"]["current_reason"]
            .as_str()
            .or_else(|| payload["reason"].as_str());
        let stopped = payload["status"]
            .as_str()
            .is_some_and(|value| status::holds_stop(value, reason));
        let current = payload["round"] == task.round
            && payload
                .get("input_generation")
                .is_none_or(|generation| *generation == task.generation);
        let entry = match payload.get("stop_entry") {
            Some(marked) => marked == true,
            None => occurrence.is_none(),
        };
        if !stopped {
            occurrence = None;
        } else if current && entry {
            let at = Arrival {
                seq: row.get::<_, i64>(0)? as u64,
                ms: row.get(1)?,
            };
            occurrence = Some((at, payload["reason"].as_str().map(str::to_owned)));
        }
    }
    Ok(occurrence)
}

/// A restart requeues the work it cut off; it stays stopped until a newer
/// turn takes it up.
fn interrupted_task(
    scope: &Scope<'_>,
    plan: &str,
    task: &StoppedTask,
) -> Result<Option<AttentionItem>> {
    let roles = [
        format!("worker:{}", task.id),
        format!("reviewer:{}", task.id),
    ];
    let Some(turn) = last_turn(scope, [&roles[0], &roles[1], &roles[1]])? else {
        return Ok(None);
    };
    if turn.status != "interrupted" {
        return Ok(None);
    }
    let (at, reason) = turn_end(scope, &turn)?;
    let mut item = scope.item(
        AttentionKind::TaskStop,
        format!("task-interrupted:{plan}:{}:{}", task.id, turn.id),
        at,
        task.title.clone(),
        "interrupted",
    );
    item.subtype = Some("interrupted".into());
    item.reason = turn.error.or(reason);
    Ok(Some(item))
}

fn last_turn(scope: &Scope<'_>, roles: [&str; 3]) -> Result<Option<LastTurn>> {
    Ok(scope
        .db
        .query_row(
            "SELECT id,role,status,error,plan_id,COALESCE(finished_ms,started_ms) FROM turns
             WHERE conversation_id=?1 AND role IN (?2,?3,?4)
             ORDER BY started_ms DESC, rowid DESC LIMIT 1",
            params![scope.conversation.id, roles[0], roles[1], roles[2]],
            |row| {
                Ok(LastTurn {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    status: row.get(2)?,
                    error: row.get(3)?,
                    plan: row.get(4)?,
                    ended_ms: row.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Where a turn's end was published, and the error recorded there.
fn turn_end(scope: &Scope<'_>, turn: &LastTurn) -> Result<(Arrival, Option<String>)> {
    let event = scope
        .db
        .query_row(
            "SELECT seq,created_ms,json_extract(payload,'$.error') FROM events
             WHERE conversation_id=?1 AND turn_id=?2 AND kind='turn_finished'
             ORDER BY seq DESC LIMIT 1",
            params![scope.conversation.id, turn.id],
            |row| {
                let at = Arrival {
                    seq: row.get::<_, i64>(0)? as u64,
                    ms: row.get(1)?,
                };
                Ok((at, row.get(2)?))
            },
        )
        .optional()?;
    Ok(event.unwrap_or((
        Arrival {
            seq: 0,
            ms: turn.ended_ms,
        },
        None,
    )))
}

impl Store {
    /// Role-level stops. The orchestration roles hand work to each other, so only
    /// the newest of their turns counts; a reviewing role counts for itself while
    /// its plan is current. None of them names a task.
    fn attention_sessions(
        &self,
        scope: &Scope<'_>,
        plan: Option<&str>,
        items: &mut Vec<AttentionItem>,
    ) -> Result<()> {
        let lanes = [
            (ORCHESTRATION_ROLES, false),
            ([AUDITOR; 3], true),
            ([PLAN_REVIEWER; 3], true),
        ];
        for (roles, plan_bound) in lanes {
            let Some(turn) = last_turn(scope, roles)? else {
                continue;
            };
            if plan_bound && turn.plan.is_some() && turn.plan.as_deref() != plan {
                continue;
            }
            let (at, reason, state) = match turn.status.as_str() {
                "failed" | "interrupted" => {
                    let (at, reason) = turn_end(scope, &turn)?;
                    (at, reason, turn.status.clone())
                }
                "done" if turn.role == PLANNER => {
                    let Some((at, payload)) = scope.planner_blocker(&turn)? else {
                        continue;
                    };
                    let payload = self.hydrate_event_payload("message", &payload)?;
                    let reason = payload["text"].as_str().map(str::to_owned);
                    (at, reason, "blocked".to_owned())
                }
                _ => continue,
            };
            let superseded: bool = scope.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM events
                 WHERE conversation_id=?1 AND kind='session_completed' AND seq>?2)",
                params![scope.conversation.id, at.seq as i64],
                |row| row.get(0),
            )?;
            if at.seq > 0 && superseded {
                continue;
            }
            let mut item = scope.item(
                AttentionKind::SessionStop,
                format!("session:{}:{}", turn.role, turn.id),
                at,
                format!("{} {state}", turn.role),
                &state,
            );
            item.plan = turn.plan;
            item.role = Some(turn.role);
            item.subtype = Some(state);
            item.reason = turn.error.or(reason);
            items.push(item);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/attention.rs"]
mod tests;
