use crate::lean::*;

impl Core {
    /// Runs again every task of `plan_id` that ended without approval
    /// (interrupted, failed, waiting for a login, needing the user, skipped).
    /// Agents start a fresh round with their durable handoff; a change
    /// that was approved but could not be integrated is integrated again.
    pub fn resume_plan(self: &Arc<Self>, conversation: &str, plan_id: &str) -> Result<Vec<Task>> {
        require(
            self.store
                .plan_belongs_to_conversation(conversation, plan_id)?,
            "plan does not belong to conversation",
        )?;
        require(
            self.store.plan_scope_id(plan_id)?.is_some(),
            "integrity error: plan has no scope",
        )?;
        if self.store.pending_scope_revision(plan_id)?.is_some() {
            return self.accept_scope_revision(conversation, plan_id);
        }
        let tasks = self.store.plan(plan_id)?;
        if !tasks.is_empty()
            && tasks
                .iter()
                .all(|task| task.status == crate::lean::tasks::status::PROPOSED)
        {
            // A plan the reviewer did not approve automatically waits for the user.
            return self.activate_reviewed_plan(conversation, plan_id);
        }
        let retry_audit = self.store.accepted_plan(conversation)?.as_deref() == Some(plan_id)
            && !tasks.is_empty()
            && tasks
                .iter()
                .all(|task| task.status == status::APPROVED && task.spec["deferred"] != true)
            && self.store.team(conversation)? != tasks::Team::NoQualityGates
            && !self.final_audit_current(conversation, plan_id)?;
        if retry_audit {
            require(
                !self.store.paused(conversation)?,
                "the session is paused; continue it before retrying the final audit",
            )?;
        }
        self.start_plan(conversation, plan_id, |store, cancel| {
            require(!cancel.load(Ordering::SeqCst), "plan start cancelled")?;
            let requeued = store.requeue_plan(conversation, plan_id)?;
            let active = store.active_plan_tasks(conversation, plan_id)?;
            let approved: std::collections::HashSet<&str> = active
                .iter()
                .filter(|task| task.status == status::APPROVED)
                .filter_map(|task| task.spec["id"].as_str())
                .collect();
            let has_runnable = active.iter().any(|task| {
                task.status == status::QUEUED
                    && task.spec["depends_on"].as_array().is_none_or(|deps| {
                        deps.iter()
                            .filter_map(serde_json::Value::as_str)
                            .all(|dep| approved.contains(dep))
                    })
            });
            if requeued > 0 && has_runnable {
                return Ok(active);
            }
            if retry_audit && store.plan(plan_id)?.iter().all(|task| task.status == status::APPROVED && task.spec["deferred"] != true) {
                return store.active_plan_tasks(conversation, plan_id);
            }
            let waiting: bool = store.db().query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks t WHERE t.conversation_id=?1 AND t.plan_id=?2
                 AND (EXISTS(SELECT 1 FROM agent_questions q WHERE q.id=json_extract(t.feedback,'$.waiting_request') AND q.state IN ('pending','awaiting_user'))
                  OR EXISTS(SELECT 1 FROM agent_answer_waits w WHERE w.request=json_extract(t.feedback,'$.waiting_request') AND w.released=0)))",
                rusqlite::params![conversation,plan_id], |row| row.get(0))?;
            Err(Error::Invalid(
                if waiting {
                    "this plan is waiting for agent answers or their revision/dependency; resolve its open questions before resuming"
                } else {
                    "this plan has nothing to resume"
                }.into(),
            ))
        })
    }

    pub fn recover_task(
        self: &Arc<Self>,
        req: TaskRecoveryRequest,
    ) -> Result<TaskRecoveryResponse> {
        self.recover_task_as(req, "user")
    }
}
