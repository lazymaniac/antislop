//! Mail for a task under manual review leaves its row as it is, so that no work
//! starts in the checkout the reviewer reads. It is applied when the review
//! ends.
use super::*;

impl Core {
    /// Whether `message` is for an agent of a task under manual review. The
    /// caller holds the conversation's source scope.
    pub(in crate::lean) fn held_by_review(&self, message: &store::AgentMessage) -> bool {
        task_role(&message.recipient)
            .is_some_and(|(task, _)| self.activity.manual_review_running(task))
    }

    /// Applies the mail that arrived for a task during its review. The caller
    /// holds the conversation's source scope.
    pub(super) fn apply_review_mail(
        &self,
        conversation: &str,
        plan: &str,
        task: &str,
    ) -> Result<()> {
        let _graph = self.locks.graph();
        let _integration = self.locks.integration();
        let before = self.store.plan(plan)?;
        let Some(reviewed) = before.iter().find(|current| current.id == task) else {
            return Ok(());
        };
        if !self.store.apply_held_mail(conversation, reviewed)? {
            return Ok(());
        }
        let after = self.store.plan(plan)?;
        self.cancel_changed_task_inputs(&before, &after);
        for task in after {
            self.announce_task(conversation, &task, None);
        }
        Ok(())
    }
}

/// Ends a manual review: applies the mail held for its task, releases the
/// operation's claim and continues the plan if the task was queued.
pub(super) fn end_review(
    core: &Arc<Core>,
    operation: OperationLease<'_>,
    conversation: &str,
    plan: &str,
    task: &str,
) {
    let source = core.locks.source(conversation);
    let held = source.lock().expect("conversation source scope");
    let applied = core.apply_review_mail(conversation, plan, task);
    drop(operation);
    drop(held);
    if let Err(error) = applied.and_then(|()| continue_queued(core, conversation, plan, task)) {
        core.notice(
            conversation,
            &format!("could not resume the task after its manual review: {error}"),
        );
    }
}

fn continue_queued(core: &Arc<Core>, conversation: &str, plan: &str, task: &str) -> Result<()> {
    let queued = core
        .store
        .task_by_id(task)?
        .is_some_and(|task| task.status == status::QUEUED);
    if queued {
        core.maybe_continue_plan(conversation, plan)?;
    }
    Ok(())
}
