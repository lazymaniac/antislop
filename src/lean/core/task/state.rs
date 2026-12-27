use crate::lean::*;
use serde_json::Value;

impl Core {
    /// The task's state for frontends; `reason` says why it stopped.
    /// `feedback` is the card's bounded result for the announced round:
    /// `null` when that round has produced none yet.
    pub(in crate::lean) fn announce_task(
        &self,
        conversation: &str,
        task: &Task,
        reason: Option<&str>,
    ) {
        let _ = self.store.append_event(
            conversation,
            None,
            Some(&task.plan_id),
            "task",
            &task_event_payload(task, reason),
        );
    }

    /// Saves the task and announces it in one transaction.
    pub(in crate::lean) fn publish_task(
        &self,
        conversation: &str,
        task: &Task,
        reason: Option<&str>,
    ) -> Result<()> {
        self.store.update_task_with_event(
            task,
            Some((conversation, &task_event_payload(task, reason))),
        )
    }

    pub(in crate::lean) fn set_status(
        &self,
        conversation: &str,
        task: &mut Task,
        status: &str,
    ) -> Result<()> {
        if status == tasks::status::APPROVED
            && crate::lean::daemon::activation::gate_approval(self, task)?
        {
            return Ok(());
        }
        self.stop(conversation, task, status, None)
    }

    /// Sets a status the task stops in, saying why (design §8.4).
    pub(in crate::lean) fn stop(
        &self,
        conversation: &str,
        task: &mut Task,
        status: &str,
        reason: Option<&str>,
    ) -> Result<()> {
        task.status = status.into();
        record_stop_reason(task, reason);
        self.publish_task(conversation, task, reason)?;
        // Such a task ran its last attempt; Retry and Restart begin another.
        if matches!(
            status,
            status::APPROVED | status::FAILED | status::CANCELLED
        ) && let Err(error) = self.store.settle_attempt_interruptions(&task.id)
        {
            // The task is stored by now, so its callers must not fail on this.
            let id = task.spec["id"].as_str().unwrap_or_default();
            let told = format!("could not settle the interrupted attempt of task {id}: {error}");
            self.notice(conversation, &told);
        }
        self.record_stop_progress(conversation, task, status)?;
        self.queue_worktree_cleanup(&task.id);
        Ok(())
    }

    fn record_stop_progress(&self, conversation: &str, task: &Task, status: &str) -> Result<()> {
        if stop_records_progress(status) {
            self.store.record_task_progress(conversation, task, None)?;
        }
        Ok(())
    }
}

fn task_event_payload(task: &Task, reason: Option<&str>) -> Value {
    // The event's reason is the card's bounded line; the whole reason is
    // already in the task's report or in the conversation, so a cut here
    // never loses evidence the user or the orchestrator can read.
    json!({"id": task.spec["id"], "task": task.id, "title": task.spec["title"],
            "status": task.status, "round": task.round,
            "reason": reason.map(|reason| tasks::bound(reason, tasks::DETAIL_LIMIT)),
            "revision_token": task_state_digest(std::slice::from_ref(task)),
            "feedback": task.feedback, "input_generation": task.input_generation,
            "stop_entry": false})
}

fn record_stop_reason(task: &mut Task, reason: Option<&str>) {
    if let Some(feedback) = task.feedback.as_mut() {
        feedback["current_reason"] = json!(reason);
    }

    if let Some(reason) = reason {
        let feedback = task
            .feedback
            .get_or_insert_with(|| json!({"round":task.round}));
        feedback["reason"] = json!(reason);
        feedback["current_reason"] = json!(reason);
    }
}

fn stop_records_progress(status: &str) -> bool {
    matches!(
        status,
        status::COORDINATING | status::NEEDS_USER | status::FAILED | status::CANCELLED
    )
}
