//! What a scheduled task does on its own thread.

use crate::lean::core::worktree::cleanup::WorktreeLease;
use crate::lean::*;

/// Runs the task to its end, then restarts it if that was asked for meanwhile.
pub(super) fn execute_task(
    core: &Arc<Core>,
    conversation: &str,
    mut task: Task,
    cancel: Arc<AtomicBool>,
    lease: Option<WorktreeLease<'_>>,
) {
    git::cancelled_by(&cancel, || {
        fail_task(core, conversation, &mut task, &cancel, lease);
    });
    for role in ["worker", "reviewer"] {
        core.finish_recovered(conversation, &format!("{role}:{}", task.id));
    }
    restart_agent(core, conversation, &task);
    core.queue_worktree_cleanup(&task.id);
}

fn fail_task(
    core: &Arc<Core>,
    conversation: &str,
    task: &mut Task,
    cancel: &AtomicBool,
    lease: Option<WorktreeLease<'_>>,
) {
    if let Err(error) = core.run_task_with_lease(conversation, task, cancel, lease) {
        core.fail_scheduled_task(conversation, task, &error, cancel);
    }
}

fn restart_agent(core: &Arc<Core>, conversation: &str, task: &Task) {
    let restart = {
        let mut active = core
            .activity
            .task_cancels
            .lock()
            .expect("task cancel mutex");
        active.remove(&task.id);
        core.activity
            .task_restarts
            .lock()
            .expect("task restart mutex")
            .remove(&task.id)
    };
    if let Some(mut request) = restart {
        let result = core
            .task_freshness_token(conversation, &request.plan, &request.task)
            .and_then(|token| {
                request.freshness_token = token;
                core.recover_task(request)
            });
        if let Err(error) = result {
            core.notice(conversation, &format!("agent restart failed: {error}"));
        }
    }
}
