use crate::lean::*;

mod scheduler;

impl Core {
    /// Dynamically schedules and runs every task whose dependencies are approved
    /// within the configured concurrency limit, using isolated writer worktrees.
    /// Tasks start immediately as soon as their dependencies finish rather than
    /// waiting for unrelated slow tasks in the same wave.
    pub(in crate::lean) fn run_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        cancel: &AtomicBool,
    ) {
        scheduler::run(self, conversation, plan_id, cancel);
    }
}
