use super::*;
use crate::lean::status;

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

fn task_query(filter: &'static str) -> String {
    format!(
        "SELECT t.id,t.plan_id,COALESCE(rn.name,''),t.spec,t.status,t.round,
                t.report,t.verdict,t.base,t.result,t.feedback,COALESCE(i.generation,0)
         FROM tasks t
         LEFT JOIN runtime_names rn ON rn.namespace='checkout' AND rn.identity={}
         LEFT JOIN task_inputs i ON i.task_id=t.id
         WHERE {filter}",
        runtime_names::TASK_IDENTITY_SQL
    )
}

mod checks;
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

    /// Latest approved result per authored id across this conversation's runs,
    /// for a fix of review findings across its own.
    pub(in crate::lean) fn approved_task_history(&self, conversation: &str) -> Result<Vec<Task>> {
        let ids = {
            let db = self.db();
            let since = fix_started_ms(&db, conversation)?;
            let mut query = db.prepare("SELECT id FROM (SELECT id,created_ms,position,row_number() OVER(PARTITION BY json_extract(spec,'$.id') ORDER BY created_ms DESC,rowid DESC) AS rank FROM tasks WHERE conversation_id=?1 AND created_ms>=?2 AND (status='approved' OR (status='stale' AND report IS NOT NULL))) WHERE rank=1 ORDER BY created_ms DESC,position")?;
            query
                .query_map(params![conversation, since], |r| r.get::<_, String>(0))?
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
        let records = query_column::<String>(
            &db,
            "SELECT spec FROM tasks WHERE plan_id=?1 AND status<>'superseded' ORDER BY position",
            [plan],
        )?;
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
        query_rows(
            &self.db(),
            "SELECT id,status,base,result FROM tasks
             WHERE conversation_id=?1 AND base IS NOT NULL AND plan_id=(
                 SELECT plan_id FROM tasks WHERE conversation_id=?1
                 ORDER BY created_ms DESC, rowid DESC LIMIT 1)",
            [conversation],
            |row| {
                Ok(ChangeBasis {
                    task: row.get(0)?,
                    status: row.get(1)?,
                    base: row.get(2)?,
                    result: row.get(3)?,
                })
            },
        )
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
        db: &Connection,
        plan_id: &str,
    ) -> Result<Vec<Task>> {
        let sql = task_query("t.plan_id=?1 AND t.status<>'superseded' ORDER BY t.position");
        let mut statement = db.prepare(&sql)?;
        let mut rows = statement.query([plan_id])?;
        let mut tasks = Vec::new();
        while let Some(row) = rows.next()? {
            tasks.push(self.decode_task_row(row)?);
        }
        Ok(tasks)
    }

    pub(in crate::lean) fn require_task(&self, id: &str) -> Result<Task> {
        self.task_by_id(id)?
            .ok_or_else(|| crate::invalid("task no longer exists"))
    }

    pub fn task_by_id(&self, task_id: &str) -> Result<Option<Task>> {
        let db = self.db();
        let mut statement = db.prepare(&task_query("t.id=?1 LIMIT 1"))?;
        let mut rows = statement.query([task_id])?;
        rows.next()?
            .map(|row| self.decode_task_row(row))
            .transpose()
    }

    fn decode_task_row(&self, row: &rusqlite::Row<'_>) -> Result<Task> {
        let content = |column: usize| -> Result<Option<String>> {
            row.get::<_, Option<String>>(column)?
                .map(|encoded| self.content.decode(&encoded))
                .transpose()
        };
        let feedback: Option<String> = row.get(10)?;
        Ok(Task {
            id: row.get(0)?,
            plan_id: row.get(1)?,
            checkout: row.get(2)?,
            spec: serde_json::from_str(&row.get::<_, String>(3)?)?,
            status: row.get(4)?,
            round: row.get::<_, i64>(5)? as u32,
            report: content(6)?,
            verdict: content(7)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?,
            base: row.get(8)?,
            result: row.get(9)?,
            feedback: feedback.as_deref().map(serde_json::from_str).transpose()?,
            input_generation: row.get(11)?,
            freshness_token: None,
            checks: None,
            obligations: None,
        })
    }

    /// The checks of one round of a task, as JSON entries.
    pub fn checks(&self, task: &str, round: u32) -> Result<Vec<Value>> {
        query_rows(
            &self.db(),
            "SELECT check_id,state,status,note FROM checks
             WHERE task_id=?1 AND round=?2 ORDER BY updated_ms, check_id",
            params![task, round],
            |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, String>(0)?, "state": row.get::<_, String>(1)?,
                    "status": row.get::<_, Option<String>>(2)?, "note": row.get::<_, String>(3)?,
                }))
            },
        )
    }
}
