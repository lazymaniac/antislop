use super::provider_blocks::{self, SwitchedTurns};
use super::*;

impl Store {
    /// Detailed history of one plan: its tasks, agents, turns, reports and verdicts.
    pub fn plan_history(&self, conversation: &str, plan_id: &str) -> Result<PlanHistory> {
        self.assemble_history(conversation, plan_id, None)
    }

    pub(super) fn assemble_history(
        &self,
        conversation: &str,
        plan_id: &str,
        page_switched: Option<&SwitchedTurns>,
    ) -> Result<PlanHistory> {
        let tasks = self.plan_history_tasks(conversation, plan_id)?;
        let db = self.db();
        let (created_ms, is_active) = plan_history_timing(&db, conversation, plan_id)?;
        let (turns, agents) =
            plan_history_sessions(&db, conversation, plan_id, &tasks, page_switched)?;
        let (reports, verdicts) = plan_history_outcomes(&tasks);
        Ok(PlanHistory {
            scope_id: plan_history_scope(&db, plan_id)?,
            id: plan_id.to_string(),
            conversation_id: conversation.to_string(),
            created_ms,
            status: plan_history_status(&tasks),
            is_active,
            tasks,
            agents,
            turns,
            reports,
            verdicts,
        })
    }

    fn plan_history_tasks(&self, conversation: &str, plan_id: &str) -> Result<Vec<Task>> {
        self.conversation(conversation)?;
        let tasks = self.plan(plan_id)?;
        crate::require(
            !tasks.is_empty(),
            &format!("no plan {plan_id} in conversation {conversation}"),
        )?;
        Ok(tasks)
    }
}

fn plan_history_timing(
    db: &rusqlite::Connection,
    conversation: &str,
    plan_id: &str,
) -> Result<(i64, bool)> {
    let created_ms: i64 = db.query_row(
        "SELECT COALESCE(
                (SELECT created_ms FROM plans WHERE id=?1 AND conversation_id=?2),
                (SELECT MIN(created_ms) FROM tasks WHERE plan_id=?1 AND conversation_id=?2),
                0
            )",
        params![plan_id, conversation],
        |row| row.get(0),
    )?;

    let active_plan_id: Option<String> = db
            .query_row(
                "SELECT plan_id FROM tasks WHERE conversation_id=?1 ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                [conversation],
                |row| row.get(0),
            )
            .optional()?;
    Ok((created_ms, active_plan_id.as_deref() == Some(plan_id)))
}

fn plan_history_sessions(
    db: &rusqlite::Connection,
    conversation: &str,
    plan_id: &str,
    tasks: &[Task],
    page_switched: Option<&SwitchedTurns>,
) -> Result<(Vec<SessionInfo>, Vec<PlanAgentInfo>)> {
    let mut turns = plan_history_turn_rows(db, conversation, plan_id, tasks)?;
    match page_switched {
        Some(switched) => provider_blocks::apply_switched_turns(switched, &mut turns),
        None => provider_blocks::name_switched_turns(db, conversation, &mut turns)?,
    }
    let agents = plan_history_agents(&turns, tasks);
    Ok((turns, agents))
}

fn plan_history_turn_rows(
    db: &rusqlite::Connection,
    conversation: &str,
    plan_id: &str,
    tasks: &[Task],
) -> Result<Vec<SessionInfo>> {
    let task_ids = serde_json::to_string(
        &tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
    )?;
    let mut turn_stmt = db.prepare(
        "SELECT id, plan_id, role, provider, session_id, status, error, upto_message, started_ms, finished_ms, pid, rowid AS sort_rowid,
                (SELECT profile FROM run_contexts WHERE turn_id=turns.id) AS profile
         FROM turns WHERE conversation_id=?1 AND plan_id=?2
         UNION ALL
         SELECT id, plan_id, role, provider, session_id, status, error, upto_message, started_ms, finished_ms, pid, rowid AS sort_rowid,
                (SELECT profile FROM run_contexts WHERE turn_id=turns.id) AS profile
         FROM turns WHERE conversation_id=?1 AND (plan_id IS NULL OR plan_id<>?2)
           AND role IN (
             SELECT 'worker:' || value FROM json_each(?3)
             UNION ALL
             SELECT 'reviewer:' || value FROM json_each(?3)
           )
         ORDER BY started_ms ASC, sort_rowid ASC",
    )?;
    Ok(turn_stmt
        .query_map([conversation, plan_id, &task_ids], |row| {
            Ok(SessionInfo {
                turn_id: row.get(0)?,
                plan_id: row.get(1)?,
                role: row.get(2)?,
                provider: row.get(3)?,
                session_id: row.get(4)?,
                status: row.get(5)?,
                error: row.get(6)?,
                upto_message: row.get::<_, i64>(7)? as u64,
                started_ms: row.get(8)?,
                finished_ms: row.get(9)?,
                pid: row.get(10)?,
                profile: row.get(12)?,
                switched_to: None,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

fn plan_history_scope(db: &rusqlite::Connection, plan_id: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT scope_id FROM plan_scopes WHERE plan_id=?1 ORDER BY revision DESC LIMIT 1",
            [plan_id],
            |row| row.get(0),
        )
        .optional()?)
}

fn plan_history_status(tasks: &[Task]) -> String {
    if tasks.iter().all(|t| t.status == "approved") {
        "approved".to_string()
    } else if tasks
        .iter()
        .any(|t| t.status == "working" || t.status == "reviewing" || t.status == "queued")
    {
        "active".to_string()
    } else if tasks.iter().all(|t| t.status == "proposed") {
        "proposed".to_string()
    } else if tasks.iter().any(|t| t.status == "failed") {
        "failed".to_string()
    } else if tasks.iter().any(|t| t.status == "cancelled") {
        "cancelled".to_string()
    } else if tasks.iter().any(|t| t.status == "coordinating") {
        "coordinating".to_string()
    } else if tasks.iter().any(|t| t.status == "needs_user") {
        "needs_user".to_string()
    } else if tasks.iter().any(|t| t.status == "revised") {
        "revised".to_string()
    } else {
        "done".to_string()
    }
}

fn plan_history_agents(turns: &[SessionInfo], tasks: &[Task]) -> Vec<PlanAgentInfo> {
    let mut agents = std::collections::BTreeMap::<String, PlanAgentInfo>::new();
    for turn in turns {
        let agent = agents
            .entry(turn.role.clone())
            .or_insert_with(|| plan_agent_for_turn(turn, tasks));
        agent.turns_count += 1;
        agent.status.clone_from(&turn.status);
        agent.provider.clone_from(&turn.provider);
        agent.profile.clone_from(&turn.profile);
    }
    agents.into_values().collect()
}

fn plan_agent_for_turn(turn: &SessionInfo, tasks: &[Task]) -> PlanAgentInfo {
    let task_id = crate::lean::task_role(&turn.role).map(|(id, _)| id);
    let task_label = task_id.and_then(|id| {
        tasks
            .iter()
            .find(|task| task.id == id)
            .and_then(|task| task.spec["id"].as_str())
            .map(str::to_owned)
    });
    PlanAgentInfo {
        role: turn.role.clone(),
        provider: turn.provider.clone(),
        profile: turn.profile.clone(),
        model: None,
        task_id: task_id.map(str::to_owned),
        task_label,
        turns_count: 0,
        status: turn.status.clone(),
    }
}

fn plan_history_outcomes(tasks: &[Task]) -> (Vec<TaskReportInfo>, Vec<TaskVerdictInfo>) {
    let mut reports = Vec::new();
    let mut verdicts = Vec::new();
    for task in tasks {
        let label = task.spec["id"].as_str().unwrap_or(&task.id).to_owned();
        add_report(task, &label, &mut reports);
        add_verdict(task, label, &mut verdicts);
    }
    (reports, verdicts)
}

fn add_report(task: &Task, label: &str, reports: &mut Vec<TaskReportInfo>) {
    if let Some(report) = &task.report {
        reports.push(TaskReportInfo {
            task_id: task.id.clone(),
            task_label: label.to_owned(),
            round: task.round,
            report: report.clone(),
        });
    }
}

fn add_verdict(task: &Task, label: String, verdicts: &mut Vec<TaskVerdictInfo>) {
    if let Some(verdict) = &task.verdict {
        verdicts.push(TaskVerdictInfo {
            task_id: task.id.clone(),
            task_label: label,
            round: task.round,
            verdict: verdict.clone(),
        });
    }
}
