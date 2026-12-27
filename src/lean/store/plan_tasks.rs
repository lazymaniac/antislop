use super::*;
use crate::lean::status;

type EncodedPlanTaskRow = (
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// What a writer's change is measured between, as long as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct ChangeBasis {
    pub task: String,
    status: String,
    base: String,
    result: Option<String>,
}

impl ChangeBasis {
    /// Whether nobody is at work on the change right now.
    pub fn settled(&self) -> bool {
        self.status != crate::lean::tasks::status::WORKING
    }
}

fn task_generation(db: &rusqlite::Connection, task: &str) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT generation FROM task_inputs WHERE task_id=?1",
            [task],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

#[path = "plan_tasks/checks.rs"]
mod checks;
#[path = "plan_tasks/dependencies.rs"]
mod dependencies;

impl Task {
    pub(in crate::lean) fn all_approved(tasks: &[Task]) -> bool {
        !tasks.is_empty() && tasks.iter().all(|task| task.status == status::APPROVED)
    }
}

impl Store {
    /// The latest plan of the conversation other than `except` that was
    /// accepted and ran (not only proposed or sent back).
    pub fn last_plan_that_ran(
        &self,
        conversation: &str,
        except: &str,
    ) -> Result<Option<Vec<Task>>> {
        let plan_id: Option<String> = self
            .db()
            .query_row(
                "SELECT plan_id FROM tasks WHERE conversation_id=?1 AND plan_id<>?2
                   AND status NOT IN ('proposed','revised')
                 ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                params![conversation, except],
                |row| row.get(0),
            )
            .optional()?;
        plan_id.map(|plan_id| self.plan(&plan_id)).transpose()
    }

    /// Every task of the conversation's latest plan with approved work,
    /// other than `except`; empty when none has any.
    pub fn last_plan_with_approvals(
        &self,
        conversation: &str,
        except: Option<&str>,
    ) -> Result<Vec<Task>> {
        let plan_id: Option<String> = self
            .db()
            .query_row(
                "SELECT plan_id FROM tasks WHERE conversation_id=?1 AND plan_id<>?2
                   AND status='approved' ORDER BY created_ms DESC, rowid DESC LIMIT 1",
                params![conversation, except.unwrap_or_default()],
                |row| row.get(0),
            )
            .optional()?;
        plan_id.map_or_else(|| Ok(Vec::new()), |plan_id| self.plan(&plan_id))
    }

    /// Latest approved result per authored id across this conversation's runs.
    pub(in crate::lean) fn approved_task_history(&self, conversation: &str) -> Result<Vec<Task>> {
        let ids = {
            let db = self.db();
            let mut query = db.prepare("SELECT id FROM (SELECT id,created_ms,position,row_number() OVER(PARTITION BY json_extract(spec,'$.id') ORDER BY created_ms DESC,rowid DESC) AS rank FROM tasks WHERE conversation_id=?1 AND (status='approved' OR (status='stale' AND report IS NOT NULL))) WHERE rank=1 ORDER BY created_ms DESC,position")?;
            query
                .query_map([conversation], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        ids.iter()
            .map(|id| {
                self.task_by_id(id)?
                    .ok_or_else(|| Error::Invalid("approved result disappeared".into()))
            })
            .collect()
    }

    /// Compact task instructions, without opening report or verdict contents.
    pub(in crate::lean) fn plan_specs(&self, plan: &str) -> Result<Vec<Value>> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT spec FROM tasks WHERE plan_id=?1 AND status<>'superseded' ORDER BY position",
        )?;
        let records = query
            .query_map([plan], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        records
            .into_iter()
            .map(|record| serde_json::from_str(&record).map_err(Into::into))
            .collect()
    }

    /// Summary of the structured completion, never operational status text.
    pub(in crate::lean) fn task_summary(&self, task: &Task) -> Result<String> {
        let result = self.completed_task_output(task)?;
        let summary = result["summary"]
            .as_str()
            .ok_or_else(|| Error::Invalid("completed worker result has no summary".into()))?;
        Ok(crate::lean::tasks::bound(summary, 2_000))
    }

    pub(in crate::lean) fn completed_task_output(&self, task: &Task) -> Result<Value> {
        self.completed_task_result(task).map(|(_, result)| result)
    }

    pub(in crate::lean) fn completed_task_result(&self, task: &Task) -> Result<(String, Value)> {
        let conversation = self.plan_conversation(&task.plan_id)?;
        let mut current = task.clone();
        let mut visited = std::collections::HashSet::new();
        loop {
            crate::require(
                visited.insert(current.id.clone()),
                "carried result contains a cycle",
            )?;
            let text: Option<String> = self.db().query_row("SELECT r.result FROM agent_results r JOIN turns t ON t.id=r.turn_id JOIN turn_scopes s ON s.turn_id=t.id JOIN turn_inputs x ON x.turn_id=t.id WHERE s.task_id=?1 AND s.round<=?2 AND x.generation=?3 AND json_extract(r.result,'$.type')='completed' AND t.role='worker:'||?1 ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1",params![current.id,current.round,current.input_generation], |r|r.get(0)).optional()?;
            if let Some(text) = text {
                return Ok((current.id, serde_json::from_str(&text)?));
            }
            if let Some(reference) = self.retained_result_ref(&current)? {
                let (text,producer):(String,String) = self.db().query_row(
                    "SELECT r.result,s.task_id FROM agent_results r JOIN turn_scopes s ON s.turn_id=r.turn_id WHERE r.turn_id=?1",
                    [reference],|r|Ok((r.get(0)?,r.get(1)?)),
                )?;
                return Ok((producer, serde_json::from_str(&text)?));
            }
            let recorded: Option<String> = self.db().query_row("SELECT producer_task_id FROM task_result_sources WHERE task_id=?1 AND generation=?2",params![current.id,current.input_generation],|r|r.get(0)).optional()?;
            if let Some(source) = recorded.as_deref() {
                let source = self.task_by_id(source)?.ok_or_else(|| {
                    Error::Invalid("carried result producer no longer exists".into())
                })?;
                crate::require(
                    self.plan_conversation(&source.plan_id)? == conversation,
                    "carried result belongs to another conversation",
                )?;
                current = source;
                continue;
            }
            if current.status == "approved"
                && current
                    .feedback
                    .as_ref()
                    .is_some_and(|feedback| feedback["manual_snapshot"].is_object())
            {
                let report = current.report.clone().unwrap_or_default();
                let summary = report
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("Manual recovery approved")
                    .to_owned();
                return Ok((
                    current.id,
                    serde_json::json!({"type":"completed","summary":summary,"report":report}),
                ));
            }
            return Err(Error::Sql(rusqlite::Error::QueryReturnedNoRows));
        }
    }

    /// Tasks of one plan, in the orchestrator's order.
    pub fn plan(&self, plan_id: &str) -> Result<Vec<Task>> {
        self.plan_on_connection(&self.db(), plan_id)
    }

    /// The writers of the newest plan that have started.
    pub(in crate::lean) fn change_bases(&self, conversation: &str) -> Result<Vec<ChangeBasis>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT id,status,base,result FROM tasks
             WHERE conversation_id=?1 AND base IS NOT NULL AND plan_id=(
                 SELECT plan_id FROM tasks WHERE conversation_id=?1
                 ORDER BY created_ms DESC, rowid DESC LIMIT 1)",
        )?;
        let rows = statement.query_map([conversation], |row| {
            Ok(ChangeBasis {
                task: row.get(0)?,
                status: row.get(1)?,
                base: row.get(2)?,
                result: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(in crate::lean) fn active_plan_tasks(
        &self,
        conversation: &str,
        plan_id: &str,
    ) -> Result<Vec<Task>> {
        let db = self.db();
        let activated: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM plan_activations WHERE plan_id=?1 AND conversation_id=?2)",
            params![plan_id, conversation],
            |row| row.get(0),
        )?;
        crate::require(activated, "plan is not active")?;
        self.plan_on_connection(&db, plan_id)
    }

    pub(in crate::lean::store) fn plan_on_connection(
        &self,
        db: &rusqlite::Connection,
        plan_id: &str,
    ) -> Result<Vec<Task>> {
        self.plan_task_rows(db, plan_id)?
            .into_iter()
            .map(|row| self.decode_plan_task(db, row))
            .collect()
    }

    fn plan_task_rows(
        &self,
        db: &rusqlite::Connection,
        plan_id: &str,
    ) -> Result<Vec<EncodedPlanTaskRow>> {
        let query = format!(
            "SELECT t.id,t.plan_id,COALESCE(rn.name,''),t.spec,t.status,t.round,t.report,t.verdict,t.base,t.result,t.feedback
             FROM tasks t
             LEFT JOIN runtime_names rn
               ON rn.namespace='checkout' AND rn.identity={}
             WHERE t.plan_id=?1 AND t.status<>'superseded'
             ORDER BY t.position",
            runtime_names::TASK_IDENTITY_SQL
        );
        let mut statement = db.prepare(&query)?;
        Ok(statement
            .query_map([plan_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?)
    }

    fn decode_plan_task(&self, db: &rusqlite::Connection, row: EncodedPlanTaskRow) -> Result<Task> {
        let (id, plan_id, checkout, spec, status, round, report, verdict, base, result, feedback) =
            row;
        Ok(Task {
            input_generation: task_generation(db, &id)?,
            id,
            plan_id,
            checkout,
            spec: serde_json::from_str(&spec)?,
            status,
            round: round as u32,
            report: self.decode_optional_text(report)?,
            verdict: self.decode_optional_json(verdict)?,
            base,
            result,
            feedback: feedback
                .map(|value| serde_json::from_str(&value))
                .transpose()?,
            freshness_token: None,
            checks: None,
            obligations: None,
        })
    }

    fn decode_optional_text(&self, text: Option<String>) -> Result<Option<String>> {
        text.map(|value| self.content.decode(&value)).transpose()
    }

    fn decode_optional_json(&self, value: Option<String>) -> Result<Option<Value>> {
        value
            .map(|encoded| self.content.decode(&encoded))
            .transpose()?
            .map(|decoded| serde_json::from_str(&decoded).map_err(Into::into))
            .transpose()
    }

    /// Records how far a reviewer is with one check of a round: `checking`
    /// while it works on it, `settled` with its status and evidence. A check
    /// already settled does not go back to `checking`; a note stays unless a
    /// new one replaces it. Returns whether the row changed.
    /// The checks of one round of a task, as JSON entries.
    pub fn checks(&self, task: &str, round: u32) -> Result<Vec<Value>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT check_id,state,status,note FROM checks
             WHERE task_id=?1 AND round=?2 ORDER BY updated_ms, check_id",
        )?;
        let rows = statement.query_map(params![task, round], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, String>(0)?, "state": row.get::<_, String>(1)?,
                "status": row.get::<_, Option<String>>(2)?, "note": row.get::<_, String>(3)?,
            }))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
