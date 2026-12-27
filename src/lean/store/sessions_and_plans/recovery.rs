use super::super::mail_and_events::log_turn_event;
use super::*;
use serde_json::json;

type RunningTurn = (String, String, Option<String>, String);

pub(super) fn running_orchestrators(tx: &rusqlite::Transaction<'_>) -> Result<Vec<String>> {
    let mut statement = tx.prepare(
        "SELECT DISTINCT conversation_id FROM turns
         WHERE status='running' AND role IN ('orchestrator','comment-orchestrator')",
    )?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?)
}

pub(super) fn record_turn_interruptions(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    for (turn, conversation, plan, role) in running_turn_rows(tx)? {
        record_turn_interruption(tx, &turn, &conversation, plan.as_deref(), &role)?;
    }
    tx.execute(
        "UPDATE turns SET status='interrupted',finished_ms=?1 WHERE status='running'
           AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.turn_id=turns.id AND p.stage<>'settled')",
        [now_ms()],
    )?;
    Ok(())
}

fn running_turn_rows(tx: &rusqlite::Transaction<'_>) -> Result<Vec<RunningTurn>> {
    let mut statement =
        tx.prepare(
            "SELECT id,conversation_id,plan_id,role FROM turns WHERE status='running'
               AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.turn_id=turns.id AND p.stage<>'settled')",
        )?;
    Ok(statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?)
}

fn record_turn_interruption(
    tx: &rusqlite::Transaction<'_>,
    turn: &str,
    conversation: &str,
    plan: Option<&str>,
    role: &str,
) -> Result<()> {
    log_turn_event(
        tx,
        conversation,
        turn,
        plan,
        "turn_finished",
        &json!({"role": role, "status": "interrupted", "error": "the daemon stopped while this turn ran"}),
        now_ms(),
    )
}

pub(super) fn unfinished_plans(tx: &rusqlite::Transaction<'_>) -> Result<Vec<(String, String)>> {
    let mut statement = tx.prepare(
        "SELECT DISTINCT conversation_id, plan_id FROM tasks
         WHERE status IN ('queued','working','reviewing')
           AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.task_id=tasks.id AND p.stage<>'settled'
             AND p.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=tasks.id),0))",
    )?;
    Ok(statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?)
}

impl Store {
    /// Queues the task whose recovered parked turn finished: the scheduler
    /// that would have taken its result ended with the previous daemon.
    pub(in crate::lean) fn requeue_recovered_task(&self, task: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let report: Option<Option<String>> = tx
            .query_row(
                "SELECT report FROM tasks WHERE id=?1 AND status IN ('working','reviewing')",
                [task],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(report) = report {
            self.mark_task_interrupted(&tx, task, report.as_deref(), false)?;
        }
        tx.commit()?;
        Ok(())
    }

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
        let durable:Option<String>=tx.query_row("SELECT r.result FROM turns t JOIN turn_scopes s ON s.turn_id=t.id JOIN turn_inputs x ON x.turn_id=t.id LEFT JOIN agent_results r ON r.turn_id=t.id WHERE s.task_id=?1 AND t.role='worker:'||?1 AND s.round=(SELECT round FROM tasks WHERE id=?1) AND x.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0) ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1",[id],|r|r.get(0)).optional()?.flatten();
        let completed = durable
            .as_ref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .is_some_and(|r| r["type"] == "completed");
        let correction:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM mail WHERE conversation_id=(SELECT conversation_id FROM tasks WHERE id=?1) AND recipient='worker:'||?1 AND delivered_turn IS NULL)",[id],|r|r.get(0))?;
        if completed && !correction {
            tx.execute("UPDATE tasks SET feedback=json_set(coalesce(feedback,'{}'),'$.resume_role','reviewer') WHERE id=?1",[id])?;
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

fn unfinished_task_rows(
    tx: &rusqlite::Transaction<'_>,
) -> Result<Vec<(String, Option<String>, String)>> {
    let mut statement = tx.prepare(
        "SELECT id,report,status FROM tasks WHERE status IN ('queued','working','reviewing')
           AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.task_id=tasks.id AND p.stage<>'settled'
             AND p.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=tasks.id),0))",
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
    let mut task = proposed_task(plan_id, spec);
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
    task.checkout = runtime_names::allocate_task(tx, plan_id, &task.id, spec)?;
    Ok(task)
}

fn proposed_task(plan_id: &str, spec: &Value) -> Task {
    Task {
        input_generation: 0,
        id: crate::id(),
        plan_id: plan_id.into(),
        checkout: String::new(),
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
        obligations: None,
    }
}

/// Closes the open approvals no agent waits for any more: those of `turn`, or
/// all of them after a restart.
pub(in crate::lean::store) fn close_open_approvals(
    tx: &rusqlite::Transaction<'_>,
    turn: Option<&str>,
    reason: &str,
) -> Result<()> {
    let open = {
        let mut query = tx.prepare(
            "SELECT id,conversation_id FROM approvals WHERE state='open' AND (?1 IS NULL OR turn_id=?1)",
        )?;
        query
            .query_map([turn], |row| {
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
                json!({"request":id,"state":"closed","reason":reason}).to_string(),
                super::super::now_ms()
            ],
        )?;
    }
    Ok(())
}
