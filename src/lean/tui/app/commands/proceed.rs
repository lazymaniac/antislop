//! What `Space` does: it takes the session one step on. The same answer names
//! the key in the key row.

use super::super::super::*;

#[cfg(test)]
mod tests;

impl App {
    /// The command that takes the session on and what the key row says of it;
    /// `None` when nothing runs and nothing has stopped.
    pub(in crate::lean::tui) fn next_step(&self) -> Option<(Command, &'static str)> {
        let view = &self.view;
        let stopped = |task: &view::TaskRow| unblock::is_blocked(&task.status);
        let steps = [
            (view.paused, Command::Continue, "space continue"),
            (self.is_running(), Command::Pause, "space pause"),
            (
                self.live_question().is_some(),
                Command::InterviewQuestion,
                "space answer",
            ),
            (view.plan_proposed(), Command::Plan, "space review plan"),
            (view.plan_resumable(), Command::Resume, "space resume plan"),
            (
                view.tasks.iter().any(stopped),
                Command::TaskActions,
                "space unblock",
            ),
            (
                view.planning_stopped,
                Command::RestartOrchestrator,
                "space restart",
            ),
        ];
        let next = steps.into_iter().find(|(applies, ..)| *applies);
        next.map(|(_, command, hint)| (command, hint))
    }

    /// The command that does what `command` asks for in this state.
    pub(in crate::lean::tui) fn meant(&self, command: Command) -> Command {
        let step = (command == Command::Proceed).then(|| self.next_step());
        step.flatten().map_or(command, |(meant, _)| meant)
    }

    pub(super) fn is_running(&self) -> bool {
        (self.view.after > 0 && !self.view.idle)
            || self.view.agents.values().any(|agent| agent.running)
    }

    /// The only thing to do about it, so nothing is asked.
    pub(super) fn restart_orchestrator(&mut self) {
        let state = unblock::Unblock::orchestrator();
        if let Some(restart) = state.choices.first().cloned() {
            self.notice = Some("Restarting the orchestrator…".into());
            self.unblock_choice(state, restart);
        }
    }
}
