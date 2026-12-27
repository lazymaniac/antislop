use super::*;
use crate::lean::core::orchestration::prompt_helpers::{blocked_report, stopped_report};
use crate::lean::daemon::activation::draining;
use crate::lean::store::FixStep;

impl Core {
    /// A plan of a fix that stopped short of its goal has not ended; its
    /// findings say so.
    pub(in crate::lean) fn note_stopped_fix(&self, conversation: &str, plan_id: &str) {
        let stopped = self.store.plan(plan_id).and_then(|tasks| {
            let revision = self.store.pending_scope_revision(plan_id)?;
            let reached = self.store.plan_reached_goal(plan_id)?;
            Ok(has_blocked_tasks(&tasks) || revision.is_some() || !reached)
        });
        match stopped {
            Ok(true) => self.note_fix_step(conversation, FixStep::Stopped),
            Ok(false) => {}
            Err(error) => self.show_review_failure(conversation, &error),
        }
    }

    pub(super) fn finish_blocked_plan(
        self: &Arc<Self>,
        conversation: &str,
        tasks: &[Task],
        cancel: &AtomicBool,
    ) {
        let mut plans = self.activity.plans.lock().expect("plans mutex");
        if cancel.load(Ordering::SeqCst) {
            plans.remove(conversation);
            return;
        }
        self.drop_blocked_audit(conversation, tasks);
        let report = blocked_report(tasks);
        let told = self
            .activity
            .blocked_seen
            .lock()
            .expect("blocked mutex")
            .insert(conversation.to_owned(), report.clone());
        if told.as_deref() != Some(report.as_str())
            && self
                .store
                .add_message(conversation, RUNTIME, &report)
                .is_ok()
        {
            self.wake(conversation);
        }
        plans.remove(conversation);
    }

    /// A blocked plan runs no audit; it claims a new one once its tasks are
    /// approved.
    pub(in crate::lean) fn drop_blocked_audit(&self, conversation: &str, tasks: &[Task]) {
        let Some(task) = tasks.first().filter(|_| has_blocked_tasks(tasks)) else {
            return;
        };
        let plan = &task.plan_id;
        let settled = self
            .store
            .settle_final_audit_interruptions(conversation, plan, None);
        if let Err(error) = settled {
            let told =
                format!("could not settle the interrupted final audit of plan {plan}: {error}");
            self.notice(conversation, &told);
        }
    }

    /// Lets the orchestrator address stopped tasks while other tasks continue.
    pub(in crate::lean) fn report_stopped_tasks(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
    ) {
        if draining(self) {
            return;
        }
        let mut tasks = self.store.plan(plan_id).unwrap_or_default();
        tasks.retain(|task| !self.task_park_recovering(&task.id));
        let Some(report) = stopped_report(&tasks) else {
            return;
        };
        let told = self
            .activity
            .blocked_seen
            .lock()
            .expect("blocked mutex")
            .insert(conversation.to_owned(), report.clone());
        if told.as_deref() != Some(report.as_str())
            && self
                .store
                .add_message(conversation, RUNTIME, &report)
                .is_ok()
        {
            self.wake(conversation);
        }
    }
}

pub(super) fn has_blocked_tasks(tasks: &[Task]) -> bool {
    tasks
        .iter()
        .any(|task| task.status != status::APPROVED || task.spec["deferred"] == true)
}
