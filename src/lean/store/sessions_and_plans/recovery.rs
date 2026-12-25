use super::*;
use crate::lean::store::mail_and_events::deliver_mail_tx;
use crate::lean::{AUDITOR, ORCHESTRATION_ROLES, PLAN_REVIEWER, task_role};
use rusqlite::{Connection, ToSql, Transaction};

type WorkflowAssignmentRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

struct TurnDetails {
    conversation: String,
    plan: Option<String>,
    role: String,
    upto: i64,
    pid: Option<u32>,
    process_started_ms: i64,
    provider: String,
    task: Option<String>,
    round: Option<i64>,
    generation: i64,
    has_context: bool,
    checkpoint: Option<String>,
}

fn turn_details(tx: &rusqlite::Transaction<'_>, turn: &str) -> Result<TurnDetails> {
    Ok(tx.query_row(
        "SELECT t.conversation_id,t.plan_id,t.role,t.upto_message,t.pid,
                coalesce((SELECT started_ms FROM native_processes p WHERE p.pid=t.pid),t.started_ms),
                t.provider,s.task_id,s.round,
                coalesce(x.generation,(SELECT generation FROM task_inputs WHERE task_id=s.task_id),0),
                EXISTS(SELECT 1 FROM run_contexts r WHERE r.turn_id=t.id),
                (SELECT result FROM tasks WHERE id=s.task_id)
         FROM turns t
         LEFT JOIN turn_scopes s ON s.turn_id=t.id
         LEFT JOIN turn_inputs x ON x.turn_id=t.id
         WHERE t.id=?1",
        [turn],
        |row| {
            Ok(TurnDetails {
                conversation: row.get(0)?,
                plan: row.get(1)?,
                role: row.get(2)?,
                upto: row.get(3)?,
                pid: row.get(4)?,
                process_started_ms: row.get(5)?,
                provider: row.get(6)?,
                task: row.get(7)?,
                round: row.get(8)?,
                generation: row.get(9)?,
                has_context: row.get(10)?,
                checkpoint: row.get(11)?,
            })
        },
    )?)
}

impl TurnDetails {
    fn claim<'a>(
        &'a self,
        turn: &'a str,
        owner_kind: &'a str,
        owner_id: &'a str,
        assignment: Option<&'a WorkflowAssignment>,
    ) -> ClaimInput<'a> {
        ClaimInput {
            owner_kind,
            owner_id,
            origin_turn_id: Some(turn),
            conversation: &self.conversation,
            plan_id: self.plan.as_deref(),
            task_id: self.task.as_deref(),
            round: self.round,
            generation: Some(self.generation),
            role: Some(&self.role),
            upto_message: Some(self.upto),
            run_context_id: self.has_context.then_some(turn),
            checkpoint_ref: self.checkpoint.as_deref(),
            payload: assignment.and_then(|a| a.payload.as_deref()),
            request_key: assignment.and_then(|a| a.request_key.as_deref()),
            binding: assignment.and_then(|a| a.binding.as_deref()),
            process: self
                .pid
                .map(|pid| (pid, self.process_started_ms, self.provider.as_str())),
        }
    }
}

fn applies_receipt(role: &str) -> bool {
    ORCHESTRATION_ROLES.contains(&role) || role.starts_with("reviewer:")
}

pub(super) fn running_orchestrators(tx: &rusqlite::Transaction<'_>) -> Result<Vec<String>> {
    let mut statement = tx.prepare(
        "SELECT DISTINCT conversation_id FROM turns
         WHERE status='running' AND (role IN ('orchestrator','comment-orchestrator')
             OR role='planner' AND EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=turns.id))
           AND NOT EXISTS(SELECT 1 FROM workflow_cancellations c
                          WHERE c.owner_kind='turn' AND c.owner_id=turns.id)",
    )?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?)
}

pub(super) fn record_turn_interruptions(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    reconcile_receipts(tx)?;
    for turn in running_turn_rows(tx)? {
        if Store::cancellation_exists_tx(tx, "turn", &turn)? {
            cancel_turn(tx, &turn)?;
            continue;
        }
        let assignment = assignment_of(tx, &turn)?;
        if let Some(assignment) = &assignment
            && Store::cancellation_exists_tx(tx, &assignment.owner_kind, &assignment.owner_id)?
        {
            cancel_turn(tx, &turn)?;
            continue;
        }
        let details = turn_details(tx, &turn)?;
        if insert_interruption_claim(tx, details.claim(&turn, "turn", &turn, None))? {
            tx.execute(
                "UPDATE mail SET delivered_turn=NULL,delivered_ms=NULL WHERE delivered_turn=?1",
                [&turn],
            )?;
            settle_successor(tx, &turn)?;
            record_turn_interruption(tx, &turn, &details)?;
        }

        let assignment = match assignment {
            Some(assignment) => Some(assignment),
            None => infer_workflow_assignment(tx, &details)?,
        };
        if let Some(a) = &assignment {
            insert_interruption_claim(
                tx,
                details.claim(&turn, &a.owner_kind, &a.owner_id, Some(a)),
            )?;
        }
    }
    record_completed_workflow_assignments(tx)?;
    tx.execute(
        "UPDATE turns SET status='interrupted',finished_ms=?1
         WHERE status='running' AND NOT EXISTS(
           SELECT 1 FROM agent_results r WHERE r.turn_id=turns.id)",
        [now_ms()],
    )?;
    Ok(())
}

fn assignment_of(db: &Connection, turn: &str) -> Result<Option<WorkflowAssignment>> {
    Ok(db
        .query_row(
            "SELECT owner_kind,owner_id,payload,request_key,binding
                 FROM turn_assignments WHERE turn_id=?1",
            [turn],
            |row| {
                Ok(WorkflowAssignment {
                    owner_kind: row.get(0)?,
                    owner_id: row.get(1)?,
                    payload: row.get(2)?,
                    request_key: row.get(3)?,
                    binding: row.get(4)?,
                })
            },
        )
        .optional()?)
}

fn reconcile_receipts(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let receipted: Vec<String> = tx
        .prepare(
            "SELECT id FROM turns t WHERE status='running'
             AND EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=t.id)",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    for turn in receipted {
        let details = turn_details(tx, &turn)?;
        let pending =
            applies_receipt(&details.role) && !Store::cancellation_exists_tx(tx, "turn", &turn)?;
        insert_interruption_claim(tx, details.claim(&turn, "turn", &turn, None))?;
        if pending {
            tx.execute(
                "UPDATE turns SET status='interrupted',finished_ms=?2 WHERE id=?1",
                params![turn, now_ms()],
            )?;
            record_turn_interruption(tx, &turn, &details)?;
        } else {
            settle_claims(tx, "origin_turn_id=?2", &[&turn])?;
            tx.execute(
                "UPDATE turns SET status='done',finished_ms=?2,error=NULL WHERE id=?1",
                params![turn, now_ms()],
            )?;
            if [PLAN_REVIEWER, AUDITOR].contains(&details.role.as_str()) {
                deliver_taken_mail(tx, &details.conversation, &turn)?;
            }
        }
    }
    Ok(())
}

fn deliver_taken_mail(tx: &Transaction<'_>, conversation: &str, turn: &str) -> Result<()> {
    let ids: Vec<u64> = tx
        .prepare("SELECT id FROM mail WHERE delivered_turn=?1 AND delivered_ms IS NULL")?
        .query_map([turn], |row| Ok(row.get::<_, i64>(0)? as u64))?
        .collect::<std::result::Result<_, _>>()?;
    if !ids.is_empty() {
        deliver_mail_tx(tx, conversation, &ids, turn)?;
    }
    Ok(())
}

fn cancel_turn(tx: &rusqlite::Transaction<'_>, turn: &str) -> Result<()> {
    tx.execute(
        "UPDATE turns SET status='cancelled',error='explicitly cancelled',finished_ms=?2 WHERE id=?1 AND status='running'",
        params![turn, now_ms()],
    )?;
    Ok(())
}

fn cancel_unfinished_orchestration_turns(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
) -> Result<()> {
    tx.execute(
        "UPDATE turns SET status='cancelled',error='explicitly cancelled',finished_ms=?2
         WHERE conversation_id=?1 AND status='interrupted'
           AND role IN ('orchestrator','comment-orchestrator','planner')
           AND EXISTS(SELECT 1 FROM interruption_claims c
                      WHERE c.origin_turn_id=turns.id AND c.owner_kind='turn'
                        AND c.disposition='pending')",
        params![conversation, now_ms()],
    )?;
    Ok(())
}

fn infer_workflow_assignment(
    tx: &rusqlite::Transaction<'_>,
    details: &TurnDetails,
) -> Result<Option<WorkflowAssignment>> {
    let Some(plan) = details.plan.as_deref() else {
        return Ok(None);
    };
    let role = details.role.as_str();
    let owner = |kind: &str, id: &str| WorkflowAssignment {
        owner_kind: kind.into(),
        owner_id: id.into(),
        payload: None,
        request_key: None,
        binding: None,
    };
    if role == PLAN_REVIEWER {
        let revision: Option<(String, String, String)> = tx
            .query_row(
                "SELECT id,request_key,proposal FROM plan_revision_jobs
                 WHERE conversation_id=?1 AND plan_id=?2 AND status='reviewing'
                 ORDER BY rowid DESC LIMIT 1",
                params![details.conversation, plan],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        return Ok(Some(match revision {
            Some((id, request_key, payload)) => WorkflowAssignment {
                payload: Some(payload),
                request_key: Some(request_key),
                ..owner("revision_job", &id)
            },
            None => owner("proposal", plan),
        }));
    }
    if role == AUDITOR {
        return Ok(Some(owner("audit", plan)));
    }
    if let Some(task) = role.strip_prefix("code-review:") {
        return Ok(Some(owner("code_review", task)));
    }
    Ok(task_role(role).map(|(task, _)| owner("task", task)))
}

fn deliver_assignment_requests(tx: &Transaction<'_>, turn: &str) -> Result<()> {
    let requested: Vec<(String, u64)> = tx
        .prepare(
            "SELECT m.conversation_id,m.id
             FROM turn_assignments a JOIN turns t ON t.id=a.turn_id,
                  json_each(a.payload,'$.requests') r
             JOIN mail m ON m.id=json_extract(r.value,'$.id')
                 AND m.conversation_id=t.conversation_id
             WHERE a.turn_id=?1 AND m.delivered_turn IS NULL",
        )?
        .query_map([turn], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)? as u64))
        })?
        .collect::<std::result::Result<_, _>>()?;
    if let Some((conversation, _)) = requested.first() {
        let ids: Vec<u64> = requested.iter().map(|(_, id)| *id).collect();
        deliver_mail_tx(tx, conversation, &ids, turn)?;
    }
    Ok(())
}

fn record_completed_workflow_assignments(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let assignments: Vec<(WorkflowAssignmentRow, i64)> = {
        let mut statement = tx.prepare(
            "SELECT a.owner_kind,a.owner_id,a.turn_id,a.payload,a.request_key,a.binding,a.event_floor
             FROM turn_assignments a JOIN turns t ON t.id=a.turn_id
             WHERE t.status='done'
               AND a.owner_kind IN ('proposal','audit','queued_review','queued_audit','code_review','manual_review','repair')",
        )?;
        statement
            .query_map([], |row| {
                Ok((
                    (
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ),
                    row.get(6)?,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?
    };
    for ((owner_kind, owner_id, turn, payload, request_key, binding), floor) in assignments {
        if Store::cancellation_exists_tx(tx, &owner_kind, &owner_id)?
            || Store::cancellation_exists_tx(tx, "turn", &turn)?
        {
            continue;
        }
        let terminal = match owner_kind.as_str() {
            "proposal" => {
                let proposed: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tasks WHERE plan_id=?1 AND status='proposed')
                     AND NOT EXISTS(SELECT 1 FROM events WHERE plan_id=?1 AND kind='plan_proposed')",
                    [&owner_id],
                    |row| row.get(0),
                )?;
                !proposed
            }
            "audit" => tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE plan_id=?1 AND kind='audit' AND seq>?2)",
                params![owner_id, floor],
                |row| row.get(0),
            )?,
            "queued_audit" => tx.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM plans WHERE id=?1)
                 OR EXISTS(SELECT 1 FROM events WHERE plan_id=?1 AND kind='audit' AND seq>?2)",
                params![owner_id, floor],
                |row| row.get(0),
            )?,
            "code_review" => tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events
                 WHERE plan_id=(SELECT plan_id FROM turns WHERE id=?2)
                   AND seq>?3 AND kind='code_review' AND json_extract(payload,'$.status')='done'
                   AND json_extract(payload,'$.id')=(SELECT json_extract(spec,'$.id') FROM tasks WHERE id=?1))",
                params![owner_id, turn, floor],
                |row| row.get(0),
            )?,
            "manual_review" => !manual_review_unapplied(tx, &owner_id, &turn, floor)?,
            "queued_review" => true,
            _ => repair_persisted(tx, &owner_id, &turn)?,
        };
        if terminal {
            deliver_assignment_requests(tx, &turn)?;
            if [
                "queued_review",
                "queued_audit",
                "code_review",
                "manual_review",
            ]
            .contains(&owner_kind.as_str())
            {
                settle_claims(tx, "origin_turn_id=?2 AND disposition='pending'", &[&turn])?;
            }
            continue;
        }
        let assignment = WorkflowAssignment {
            owner_kind,
            owner_id,
            payload,
            request_key,
            binding,
        };
        let details = turn_details(tx, &turn)?;
        insert_interruption_claim(
            tx,
            details.claim(
                &turn,
                &assignment.owner_kind,
                &assignment.owner_id,
                Some(&assignment),
            ),
        )?;
    }
    Ok(())
}

fn manual_review_unapplied(
    tx: &Transaction<'_>,
    task: &str,
    turn: &str,
    floor: i64,
) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks k JOIN turn_scopes s ON s.turn_id=?2 AND s.task_id=k.id
             WHERE k.id=?1 AND k.round=s.round AND k.status IN ('reviewing','needs_user')
               AND json_extract(k.feedback,'$.manual_review_round')=k.round)
           AND NOT EXISTS(SELECT 1 FROM events WHERE kind='task_recovery' AND seq>?3
               AND json_extract(payload,'$.task')=?1)",
        params![task, turn, floor],
        |row| row.get(0),
    )?)
}

fn repair_persisted(tx: &rusqlite::Transaction<'_>, task: &str, turn: &str) -> Result<bool> {
    let unapplied: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks k JOIN turns t ON t.id=?2
         JOIN turn_scopes s ON s.turn_id=t.id
         WHERE k.id=?1 AND k.round=s.round
           AND t.rowid>json_extract(k.feedback,'$.repair.after'))",
        params![task, turn],
        |row| row.get(0),
    )?;
    Ok(!unapplied)
}

fn running_turn_rows(tx: &rusqlite::Transaction<'_>) -> Result<Vec<String>> {
    let mut statement =
        tx.prepare("SELECT id FROM turns WHERE status='running' AND NOT EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=turns.id)")?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?)
}

fn record_turn_interruption(
    tx: &rusqlite::Transaction<'_>,
    turn: &str,
    details: &TurnDetails,
) -> Result<()> {
    tx.execute(
        "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms) VALUES(?1,?2,?3,'turn_finished',?4,?5)",
        params![details.conversation, turn, details.plan, serde_json::json!({"role": details.role, "status": "interrupted", "error": "the daemon stopped while this turn ran"}).to_string(), now_ms()],
    )?;
    Ok(())
}

pub(super) fn unfinished_plans(tx: &rusqlite::Transaction<'_>) -> Result<Vec<(String, String)>> {
    let mut statement = tx.prepare(
        "SELECT DISTINCT conversation_id, plan_id FROM tasks
         WHERE status IN ('queued','working','reviewing')",
    )?;
    Ok(statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?)
}

impl Store {
    pub(super) fn mark_tasks_interrupted(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        for (id, report, task_status) in unfinished_task_rows(tx)? {
            self.mark_task_interrupted(tx, &id, report.as_deref(), task_status != "queued")?;
        }
        Ok(())
    }

    fn mark_task_interrupted(
        &self,
        tx: &rusqlite::Transaction<'_>,
        id: &str,
        report: Option<&str>,
        was_running: bool,
    ) -> Result<()> {
        if return_manual_review(tx, id)? {
            return Ok(());
        }
        let durable: Option<(String, Option<String>)> = tx.query_row("SELECT t.id,r.result FROM turns t JOIN turn_scopes s ON s.turn_id=t.id JOIN turn_inputs x ON x.turn_id=t.id LEFT JOIN agent_results r ON r.turn_id=t.id WHERE s.task_id=?1 AND t.role='worker:'||?1 AND s.round=(SELECT round FROM tasks WHERE id=?1) AND x.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0) AND NOT EXISTS(SELECT 1 FROM turn_assignments a WHERE a.turn_id=t.id AND a.owner_kind='repair') ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let (durable_turn, durable) = durable.unzip();
        let durable = durable.flatten();
        let durable_type = durable
            .as_ref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|r| r["type"].as_str().map(str::to_owned));
        let completed = durable_type.as_deref() == Some("completed");
        let correction: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM mail WHERE conversation_id=(SELECT conversation_id FROM tasks WHERE id=?1) AND recipient='worker:'||?1 AND delivered_turn IS NULL)",[id],|r|r.get(0))?;
        let blocked = matches!(durable_type.as_deref(), Some("blocked" | "needs_input"));
        if was_running && completed && !correction {
            tx.execute("UPDATE tasks SET feedback=json_set(coalesce(feedback,'{}'),'$.resume_role','reviewer') WHERE id=?1",[id])?;
        }
        if was_running && (completed || blocked) {
            tx.execute("UPDATE tasks SET feedback=json_set(coalesce(feedback,'{}'),'$.interrupted_result',?2) WHERE id=?1",params![id,durable_turn])?;
        }
        if was_running && let Some(review) = unsettled_review(tx, id)? {
            tx.execute("UPDATE tasks SET feedback=json_set(coalesce(feedback,'{}'),'$.unsettled_review',?2) WHERE id=?1",params![id,review.turn_id])?;
        }
        let mut text = interrupted_report(self, report, was_running)?;
        if text.is_none() && completed {
            let result: Value =
                serde_json::from_str(durable.as_deref().expect("completed result"))?;
            text = interrupted_report(self, result["report"].as_str(), was_running)?;
        }
        let encoded = text
            .as_deref()
            .map(|text| self.content.encode(text))
            .transpose()?;
        tx.execute(
            "UPDATE tasks SET status='queued',report=?2 WHERE id=?1",
            params![id, encoded],
        )?;
        Ok(())
    }
}

fn return_manual_review(tx: &Transaction<'_>, task: &str) -> Result<bool> {
    Ok(tx.execute(
        "UPDATE tasks SET status='needs_user',
             feedback=json_set(feedback,'$.reason',?2,'$.current_reason',?2)
         WHERE id=?1 AND status='reviewing'
           AND json_extract(feedback,'$.manual_review_round')=round",
        params![
            task,
            "the manual snapshot review was interrupted before it finished"
        ],
    )? > 0)
}

fn unsettled_review(db: &Connection, task: &str) -> Result<Option<TaskTurnResult>> {
    Ok(db
        .query_row(
            "SELECT t.id,r.result FROM turns t
             JOIN agent_results r ON r.turn_id=t.id
             JOIN turn_scopes s ON s.turn_id=t.id
             JOIN turn_inputs x ON x.turn_id=t.id
             JOIN tasks k ON k.id=s.task_id
             WHERE k.id=?1 AND s.round=k.round
               AND x.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=k.id),0)
               AND t.role='reviewer:'||?1
               AND NOT EXISTS(SELECT 1 FROM turn_assignments a
                              WHERE a.turn_id=t.id AND a.owner_kind='repair')
               AND json_extract(r.result,'$.type') IN ('review','needs_input')
               AND json_extract(k.feedback,'$.coverage') IS NULL
               AND t.rowid=(SELECT max(l.rowid) FROM turns l
                   JOIN turn_scopes ls ON ls.turn_id=l.id
                   JOIN turn_inputs lx ON lx.turn_id=l.id
                   WHERE ls.task_id=?1 AND ls.round=k.round AND lx.generation=x.generation
                     AND l.role IN ('worker:'||?1,'reviewer:'||?1)
                     AND NOT EXISTS(SELECT 1 FROM turn_assignments la
                                    WHERE la.turn_id=l.id AND la.owner_kind='repair'))",
            [task],
            |row| {
                Ok(TaskTurnResult {
                    turn_id: row.get(0)?,
                    result: row.get(1)?,
                })
            },
        )
        .optional()?)
}

fn unfinished_task_rows(
    tx: &rusqlite::Transaction<'_>,
) -> Result<Vec<(String, Option<String>, String)>> {
    let mut statement = tx.prepare(
        "SELECT id,report,status FROM tasks WHERE status IN ('queued','working','reviewing')",
    )?;
    Ok(statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?)
}

fn interrupted_report(
    store: &Store,
    report: Option<&str>,
    was_running: bool,
) -> Result<Option<String>> {
    let mut text = report
        .map(|report| store.content.decode(report))
        .transpose()?
        .unwrap_or_default();
    const NOTICE: &str = "[interrupted] the daemon stopped while this task ran";
    if !text
        .lines()
        .any(|line| !line.trim().is_empty() && line.trim() != NOTICE)
    {
        // A restart notice is runtime state, never a completed worker report.
        // Normalize old notice-only rows too, so fresh tasks start with a worker.
        return Ok(None);
    }
    if was_running && !text.trim_end().ends_with(NOTICE) {
        text.push_str("\n\n");
        text.push_str(NOTICE);
    }
    Ok(Some(text))
}

pub(super) fn insert_proposed_tasks(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    plan_id: &str,
    specs: &[Value],
    now: i64,
) -> Result<Vec<Task>> {
    specs
        .iter()
        .enumerate()
        .map(|(position, spec)| {
            insert_proposed_task(tx, conversation, plan_id, position, spec, now)
        })
        .collect()
}

fn insert_proposed_task(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    plan_id: &str,
    position: usize,
    spec: &Value,
    now: i64,
) -> Result<Task> {
    let task = proposed_task(plan_id, spec);
    tx.execute(
        "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms)
         VALUES(?1,?2,?3,?4,?5,'proposed',?6)",
        params![
            task.id,
            conversation,
            plan_id,
            position as i64,
            spec.to_string(),
            now
        ],
    )?;
    Ok(task)
}

fn proposed_task(plan_id: &str, spec: &Value) -> Task {
    Task {
        input_generation: 0,
        id: crate::id(),
        plan_id: plan_id.into(),
        spec: spec.clone(),
        status: "proposed".into(),
        round: 0,
        report: None,
        verdict: None,
        base: None,
        result: None,
        feedback: None,
        freshness_token: None,
        checks: None,
    }
}

/// After a restart no agent waits for an approval any more.
pub(super) fn close_open_approvals(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    let open = {
        let mut query =
            tx.prepare("SELECT id,conversation_id FROM approvals WHERE state='open'")?;
        query
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for (id, conversation) in open {
        tx.execute("UPDATE approvals SET state='closed' WHERE id=?1", [&id])?;
        tx.execute(
            "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'approval_resolved',?2,?3)",
            rusqlite::params![
                conversation,
                serde_json::json!({"request":id,"state":"closed","reason":"restart"}).to_string(),
                super::super::now_ms()
            ],
        )?;
    }
    Ok(())
}

pub(in crate::lean::store) fn turn_interrupted(
    db: &rusqlite::Connection,
    turn: &str,
) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM interruption_claims WHERE origin_turn_id=?1)",
        [turn],
        |row| row.get(0),
    )?)
}

pub(in crate::lean) struct CommittedReply {
    pub turn: String,
    pub role: String,
    pub upto: u64,
    pub result: String,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct TaskTurnResult {
    pub turn_id: String,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct TaskRecovery {
    pub worker_origin: Option<String>,
    pub reviewer_origin: Option<String>,
    pub worker_result: Option<TaskTurnResult>,
    pub reviewer_result: Option<TaskTurnResult>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct RepairRecovery {
    pub origin_turn_id: String,
    pub result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterruptionClaim {
    pub id: String,
    pub claim_key: String,
    pub owner_kind: String,
    pub owner_id: String,
    pub origin_turn_id: Option<String>,
    pub conversation_id: String,
    pub plan_id: Option<String>,
    pub task_id: Option<String>,
    pub round: Option<i64>,
    pub generation: Option<i64>,
    pub role: Option<String>,
    pub upto_message: Option<i64>,
    pub run_context_id: Option<String>,
    pub checkpoint_ref: Option<String>,
    pub payload: Option<String>,
    pub request_key: Option<String>,
    pub binding: Option<String>,
    pub pid: Option<u32>,
    pub process_started_ms: Option<i64>,
    pub provider: Option<String>,
    pub disposition: String,
    pub successor_turn_id: Option<String>,
    pub created_ms: i64,
    pub settled_ms: Option<i64>,
}

struct ClaimInput<'a> {
    owner_kind: &'a str,
    owner_id: &'a str,
    origin_turn_id: Option<&'a str>,
    conversation: &'a str,
    plan_id: Option<&'a str>,
    task_id: Option<&'a str>,
    round: Option<i64>,
    generation: Option<i64>,
    role: Option<&'a str>,
    upto_message: Option<i64>,
    run_context_id: Option<&'a str>,
    checkpoint_ref: Option<&'a str>,
    payload: Option<&'a str>,
    request_key: Option<&'a str>,
    binding: Option<&'a str>,
    process: Option<(u32, i64, &'a str)>,
}

fn interruption_key(owner_kind: &str, owner_id: &str, origin: Option<&str>) -> String {
    format!("{owner_kind}:{owner_id}:{}", origin.unwrap_or_default())
}

fn insert_interruption_claim(
    tx: &rusqlite::Transaction<'_>,
    input: ClaimInput<'_>,
) -> Result<bool> {
    let (pid, started, provider) = input
        .process
        .map(|(pid, started, provider)| (Some(pid), Some(started), Some(provider)))
        .unwrap_or((None, None, None));
    let changed = tx.execute(
        "INSERT OR IGNORE INTO interruption_claims(
           id,claim_key,owner_kind,owner_id,origin_turn_id,conversation_id,plan_id,
           task_id,round,generation,role,upto_message,run_context_id,checkpoint_ref,
           payload,request_key,binding,pid,process_started_ms,provider,disposition,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,'pending',?21)",
        params![
            crate::id(),
            interruption_key(input.owner_kind, input.owner_id, input.origin_turn_id),
            input.owner_kind,
            input.owner_id,
            input.origin_turn_id,
            input.conversation,
            input.plan_id,
            input.task_id,
            input.round,
            input.generation,
            input.role,
            input.upto_message,
            input.run_context_id,
            input.checkpoint_ref,
            input.payload,
            input.request_key,
            input.binding,
            pid,
            started,
            provider,
            now_ms()
        ],
    )?;
    Ok(changed == 1)
}

fn decode_claim(row: &rusqlite::Row<'_>) -> rusqlite::Result<InterruptionClaim> {
    Ok(InterruptionClaim {
        id: row.get(0)?,
        claim_key: row.get(1)?,
        owner_kind: row.get(2)?,
        owner_id: row.get(3)?,
        origin_turn_id: row.get(4)?,
        conversation_id: row.get(5)?,
        plan_id: row.get(6)?,
        task_id: row.get(7)?,
        round: row.get(8)?,
        generation: row.get(9)?,
        role: row.get(10)?,
        upto_message: row.get(11)?,
        run_context_id: row.get(12)?,
        checkpoint_ref: row.get(13)?,
        payload: row.get(14)?,
        request_key: row.get(15)?,
        binding: row.get(16)?,
        pid: row.get(17)?,
        process_started_ms: row.get(18)?,
        provider: row.get(19)?,
        disposition: row.get(20)?,
        successor_turn_id: row.get(21)?,
        created_ms: row.get(22)?,
        settled_ms: row.get(23)?,
    })
}

const CLAIM_COLS: &str = "id,claim_key,owner_kind,owner_id,origin_turn_id,conversation_id,plan_id,task_id,round,generation,role,upto_message,run_context_id,checkpoint_ref,payload,request_key,binding,pid,process_started_ms,provider,disposition,successor_turn_id,created_ms,settled_ms";

fn query_claims(
    db: &Connection,
    condition: &str,
    values: &[&dyn ToSql],
) -> Result<Vec<InterruptionClaim>> {
    let mut statement = db.prepare(&format!(
        "SELECT {CLAIM_COLS} FROM interruption_claims WHERE {condition}"
    ))?;
    Ok(statement
        .query_map(values, decode_claim)?
        .collect::<std::result::Result<_, _>>()?)
}

fn newest_claim(
    db: &Connection,
    condition: &str,
    values: &[&dyn ToSql],
) -> Result<Option<InterruptionClaim>> {
    let newest = format!("{condition} ORDER BY created_ms DESC LIMIT 1");
    Ok(query_claims(db, &newest, values)?.pop())
}

fn settle_claims(db: &Connection, condition: &str, values: &[&dyn ToSql]) -> Result<usize> {
    let now = now_ms();
    let mut bound: Vec<&dyn ToSql> = vec![&now];
    bound.extend_from_slice(values);
    Ok(db.execute(
        &format!(
            "UPDATE interruption_claims SET disposition='settled',settled_ms=?1 WHERE {condition}"
        ),
        bound.as_slice(),
    )?)
}

fn settle_successor(db: &Connection, successor: &str) -> Result<usize> {
    settle_claims(
        db,
        "successor_turn_id=?2 AND disposition='successor'",
        &[&successor],
    )
}

impl Store {
    pub(in crate::lean) fn record_explicit_cancellation(&self, conversation: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let now = now_ms();
        tx.execute(
            "INSERT OR REPLACE INTO workflow_cancellations(owner_kind,owner_id,conversation_id,created_ms)
             SELECT 'turn',id,conversation_id,?2 FROM turns
             WHERE conversation_id=?1 AND status='running'",
            params![conversation, now],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO workflow_cancellations(owner_kind,owner_id,conversation_id,created_ms)
             SELECT a.owner_kind,a.owner_id,t.conversation_id,?2
             FROM turn_assignments a JOIN turns t ON t.id=a.turn_id
             WHERE t.conversation_id=?1 AND t.status='running'",
            params![conversation, now],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO workflow_cancellations(owner_kind,owner_id,conversation_id,created_ms)
             SELECT 'revision_job',id,conversation_id,?2 FROM plan_revision_jobs
             WHERE conversation_id=?1 AND status='reviewing'",
            params![conversation, now],
        )?;
        cancel_unfinished_orchestration_turns(&tx, conversation)?;
        settle_claims(
            &tx,
            "conversation_id=?2 AND disposition='pending'",
            &[&conversation],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn workflow_cancellation_exists(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<bool> {
        Self::cancellation_exists_tx(&self.db(), owner_kind, owner_id)
    }

    pub(in crate::lean::store) fn cancellation_exists_tx(
        db: &Connection,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_cancellations WHERE owner_kind=?1 AND owner_id=?2)",
            params![owner_kind, owner_id],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean::store) fn clear_workflow_cancellation_tx(
        tx: &rusqlite::Transaction<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<()> {
        tx.execute(
            "DELETE FROM workflow_cancellations WHERE owner_kind=?1 AND owner_id=?2",
            params![owner_kind, owner_id],
        )?;
        Ok(())
    }

    pub fn pending_interruption_claims(
        &self,
        conversation: &str,
    ) -> Result<Vec<InterruptionClaim>> {
        query_claims(
            &self.db(),
            "conversation_id=?1 AND disposition='pending' ORDER BY created_ms",
            &[&conversation],
        )
    }

    pub fn pending_interruption_claims_all(&self) -> Result<Vec<InterruptionClaim>> {
        query_claims(&self.db(), "disposition='pending' ORDER BY created_ms", &[])
    }

    pub fn interruption_claim_for_turn(&self, origin: &str) -> Result<Option<InterruptionClaim>> {
        newest_claim(
            &self.db(),
            "origin_turn_id=?1 AND owner_kind='turn'",
            &[&origin],
        )
    }

    pub fn pending_workflow_interruption(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<Option<InterruptionClaim>> {
        newest_claim(
            &self.db(),
            "owner_kind=?1 AND owner_id=?2 AND disposition='pending'",
            &[&owner_kind, &owner_id],
        )
    }

    pub fn workflow_interruption(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<Option<InterruptionClaim>> {
        newest_claim(
            &self.db(),
            "owner_kind=?1 AND owner_id=?2",
            &[&owner_kind, &owner_id],
        )
    }

    pub fn recovery_origin_for_task(&self, task: &str, role: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT origin_turn_id FROM interruption_claims
             WHERE owner_kind='turn' AND task_id=?1 AND role=?2
               AND disposition='pending' AND origin_turn_id IS NOT NULL
             ORDER BY created_ms DESC LIMIT 1",
                params![task, role],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(in crate::lean) fn load_attempt_recovery(&self, task: &Task) -> Result<TaskRecovery> {
        let db = self.db();
        let worker_role = format!("worker:{}", task.id);
        let reviewer_role = format!("reviewer:{}", task.id);
        let round = i64::from(task.round);
        let generation = task.input_generation;
        let pending_origin = |role: &str| {
            db.query_row(
                "SELECT c.origin_turn_id FROM interruption_claims c
                 WHERE c.owner_kind='turn' AND c.task_id=?1 AND c.role=?2
                   AND c.disposition='pending' AND c.origin_turn_id IS NOT NULL
                   AND coalesce(c.round,?3)=?3 AND coalesce(c.generation,?4)=?4
                   AND NOT EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=c.origin_turn_id)
                   AND NOT EXISTS(SELECT 1 FROM interruption_claims rc
                                  WHERE rc.origin_turn_id=c.origin_turn_id AND rc.owner_kind='repair')
                 ORDER BY c.created_ms DESC LIMIT 1",
                params![task.id, role, round, generation],
                |row| row.get(0),
            )
            .optional()
        };
        let worker_origin = pending_origin(&worker_role)?;
        let reviewer_origin = pending_origin(&reviewer_role)?;
        let worker_result = db
            .query_row(
                "SELECT t.id,r.result FROM turns t
                 JOIN agent_results r ON r.turn_id=t.id
                 JOIN turn_scopes s ON s.turn_id=t.id
                 JOIN turn_inputs i ON i.turn_id=t.id
                 WHERE s.task_id=?1 AND s.round=?2 AND i.generation=?3
                   AND t.role=?4 AND t.status IN ('done','interrupted')
                   AND NOT EXISTS(SELECT 1 FROM turn_assignments a
                                  WHERE a.turn_id=t.id AND a.owner_kind='repair')
                 ORDER BY t.rowid DESC LIMIT 1",
                params![task.id, round, generation, worker_role],
                |row| {
                    Ok(TaskTurnResult {
                        turn_id: row.get(0)?,
                        result: row.get(1)?,
                    })
                },
            )
            .optional()?;
        let marked = task
            .feedback
            .as_ref()
            .and_then(|feedback| feedback["unsettled_review"].as_str());
        let reviewer_result = unsettled_review(&db, &task.id)?
            .filter(|review| Some(review.turn_id.as_str()) == marked);
        Ok(TaskRecovery {
            worker_origin,
            reviewer_origin,
            worker_result,
            reviewer_result,
        })
    }

    pub(in crate::lean) fn round_started_ms(&self, task: &Task) -> Result<Option<i64>> {
        Ok(self.db().query_row(
            "SELECT min(t.started_ms) FROM turns t
             JOIN turn_scopes s ON s.turn_id=t.id
             JOIN turn_inputs i ON i.turn_id=t.id
             WHERE s.task_id=?1 AND s.round=?2 AND i.generation=?3",
            params![task.id, i64::from(task.round), task.input_generation],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean) fn pending_repair_recovery(
        &self,
        task: &Task,
    ) -> Result<Option<RepairRecovery>> {
        let round = i64::from(task.round);
        let generation = task.input_generation;
        Ok(self
            .db()
            .query_row(
                "SELECT c.origin_turn_id,r.result FROM interruption_claims c
                 LEFT JOIN agent_results r ON r.turn_id=c.origin_turn_id
                 WHERE c.owner_kind='repair' AND c.owner_id=?1
                   AND c.disposition='pending' AND c.origin_turn_id IS NOT NULL
                   AND coalesce(c.round,?2)=?2 AND coalesce(c.generation,?3)=?3
                 ORDER BY c.created_ms DESC LIMIT 1",
                params![task.id, round, generation],
                |row| {
                    Ok(RepairRecovery {
                        origin_turn_id: row.get(0)?,
                        result: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn claim_interruption_successor(&self, origin: &str, successor: &str) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let changed = tx.execute(
            "UPDATE interruption_claims SET disposition='successor',successor_turn_id=?2
             WHERE origin_turn_id=?1 AND disposition='pending' AND successor_turn_id IS NULL",
            params![origin, successor],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn settle_interruption_claim(&self, origin: &str) -> Result<bool> {
        Ok(settle_claims(
            &self.db(),
            "origin_turn_id=?2 AND disposition='successor' AND successor_turn_id IS NOT NULL",
            &[&origin],
        )? > 0)
    }

    pub fn settle_recovery_successor(&self, successor: &str) -> Result<bool> {
        Ok(settle_successor(&self.db(), successor)? > 0)
    }

    pub fn reconcile_interruption_claim(&self, origin: &str) -> Result<Option<InterruptionClaim>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let status: Option<String> = tx
            .query_row("SELECT status FROM turns WHERE id=?1", [origin], |row| {
                row.get(0)
            })
            .optional()?;
        if matches!(status.as_deref(), Some("done" | "cancelled"))
            || Self::cancellation_exists_tx(&tx, "turn", origin)?
        {
            settle_claims(
                &tx,
                "origin_turn_id=?2 AND disposition<>'settled'",
                &[&origin],
            )?;
        }
        tx.commit()?;
        drop(db);
        self.interruption_claim_for_turn(origin)
    }

    pub(in crate::lean) fn turn_assignment(
        &self,
        turn: &str,
    ) -> Result<Option<WorkflowAssignment>> {
        assignment_of(&self.db(), turn)
    }

    pub(in crate::lean::store) fn record_revision_interruption_tx(
        tx: &rusqlite::Transaction<'_>,
        job: &str,
        conversation: &str,
        plan_id: Option<&str>,
        origin_turn_id: Option<&str>,
        payload: &str,
        request_key: &str,
    ) -> Result<()> {
        let inserted = insert_interruption_claim(
            tx,
            ClaimInput {
                owner_kind: "revision_job",
                owner_id: job,
                origin_turn_id,
                conversation,
                plan_id,
                task_id: None,
                round: None,
                generation: None,
                role: None,
                upto_message: None,
                run_context_id: origin_turn_id,
                checkpoint_ref: None,
                payload: Some(payload),
                request_key: Some(request_key),
                binding: None,
                process: None,
            },
        )?;
        if !inserted {
            tx.execute(
                "UPDATE interruption_claims
                 SET disposition='pending',successor_turn_id=NULL,settled_ms=NULL,created_ms=?2
                 WHERE claim_key=?1 AND disposition<>'pending'",
                params![
                    interruption_key("revision_job", job, origin_turn_id),
                    now_ms()
                ],
            )?;
        }
        Ok(())
    }

    pub fn settle_workflow_interruption(&self, owner_kind: &str, owner_id: &str) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let settled = self.settle_workflow_interruption_tx(&tx, owner_kind, owner_id)?;
        tx.commit()?;
        Ok(settled)
    }

    pub(in crate::lean::store) fn settle_workflow_interruption_tx(
        &self,
        tx: &rusqlite::Transaction<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<bool> {
        Ok(settle_claims(
            tx,
            "disposition='pending' AND ((owner_kind=?2 AND owner_id=?3)
               OR origin_turn_id IN (SELECT origin_turn_id FROM interruption_claims
                                     WHERE owner_kind=?2 AND owner_id=?3))",
            &[&owner_kind, &owner_id],
        )? > 0)
    }

    pub(in crate::lean) fn claim_unstarted_final_audit(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM interruption_claims WHERE claim_key=?1 AND disposition='settled'",
            [interruption_key("audit", plan, None)],
        )?;
        insert_interruption_claim(
            &tx,
            ClaimInput {
                owner_kind: "audit",
                owner_id: plan,
                origin_turn_id: None,
                conversation,
                plan_id: Some(plan),
                task_id: None,
                round: None,
                generation: None,
                role: Some(AUDITOR),
                upto_message: None,
                run_context_id: None,
                checkpoint_ref: None,
                payload: None,
                request_key: None,
                binding: None,
                process: None,
            },
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean::store) fn settle_unstarted_audit_claim_tx(
        tx: &Transaction<'_>,
        plan: &str,
    ) -> Result<()> {
        settle_claims(
            tx,
            "claim_key=?2 AND disposition='pending'",
            &[&interruption_key("audit", plan, None)],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn supersede_audit_cancellation(&self, plan: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        Self::clear_workflow_cancellation_tx(&tx, "audit", plan)?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn settle_final_audit_interruptions(
        &self,
        conversation: &str,
        plan: &str,
        origin: Option<&str>,
    ) -> Result<()> {
        settle_claims(
            &self.db(),
            "conversation_id=?2 AND disposition<>'settled' AND (
               (owner_kind='audit' AND owner_id=?3)
               OR (?4 IS NOT NULL AND origin_turn_id=?4))",
            &[&conversation, &plan, &origin],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn settle_task_interruptions(&self, task: &str) -> Result<()> {
        settle_claims(
            &self.db(),
            "disposition='pending' AND (task_id=?2
               OR owner_kind IN ('task','repair','code_review') AND owner_id=?2
               OR origin_turn_id IN (SELECT origin_turn_id FROM interruption_claims
                                     WHERE owner_kind IN ('task','repair','code_review') AND owner_id=?2))",
            &[&task],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn committed_reply(
        &self,
        conversation: &str,
    ) -> Result<Option<CommittedReply>> {
        let latest = self.last_orchestration_turn(conversation)?;
        let reply = self
            .db()
            .query_row(
                "SELECT t.id,t.role,t.upto_message,r.result,
                        EXISTS(SELECT 1 FROM interruption_claims p
                               WHERE p.conversation_id=c.conversation_id AND p.owner_kind='proposal'
                                 AND p.disposition='pending' AND p.created_ms>=c.created_ms
                                 AND p.origin_turn_id<>c.origin_turn_id)
                 FROM interruption_claims c
                 JOIN turns t ON t.id=c.origin_turn_id
                 JOIN agent_results r ON r.turn_id=t.id
                 WHERE c.conversation_id=?1 AND c.owner_kind='turn' AND c.disposition='pending'
                   AND t.status='interrupted' AND t.role IN ('orchestrator','comment-orchestrator','planner')
                 ORDER BY t.rowid DESC LIMIT 1",
                [conversation],
                |row| {
                    Ok(CommittedReply {
                        turn: row.get(0)?,
                        role: row.get(1)?,
                        upto: row.get::<_, i64>(2)? as u64,
                        result: row.get(3)?,
                        current: !row.get::<_, bool>(4)?,
                    })
                },
            )
            .optional()?;
        Ok(reply.map(|mut reply| {
            reply.current &= latest.is_some_and(|turn| turn.id == reply.turn);
            reply
        }))
    }

    pub(in crate::lean) fn complete_committed_turn(&self, turn: &str, applied: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let now = now_ms();
        tx.execute(
            "UPDATE turns SET status='done',finished_ms=?2,error=NULL
             WHERE id=?1 AND status='interrupted'",
            params![turn, now],
        )?;
        settle_claims(&tx, "origin_turn_id=?2 AND disposition='pending'", &[&turn])?;
        tx.execute(
            "UPDATE mail SET delivered_turn=CASE WHEN ?3 THEN delivered_turn END,
                             delivered_ms=CASE WHEN ?3 THEN ?2 END
             WHERE delivered_turn=?1 AND delivered_ms IS NULL",
            params![turn, now, applied],
        )?;
        if applied {
            deliver_assignment_requests(&tx, turn)?;
        }
        tx.execute(
            "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms)
             SELECT conversation_id,id,plan_id,'turn_finished',json_object('role',role,'status','done'),?2
             FROM turns WHERE id=?1",
            params![turn, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn turn_interrupted(&self, turn: &str) -> Result<bool> {
        turn_interrupted(&self.db(), turn)
    }

    pub(in crate::lean) fn supersede_interruptions(
        &self,
        conversation: &str,
        role: &str,
        assignment: Option<&WorkflowAssignment>,
    ) -> Result<()> {
        let (kind, id) = assignment.map_or(("", ""), |a| (&a.owner_kind, &a.owner_id));
        settle_claims(
            &self.db(),
            "conversation_id=?2 AND disposition='pending' AND (
               (owner_kind='turn' AND (role=?3 OR task_id=?5))
               OR (owner_kind=?4 AND (owner_id=?5 OR ?4 IN ('proposal','audit','revision_job'))))",
            &[&conversation, &role, &kind, &id],
        )?;
        Ok(())
    }
}
