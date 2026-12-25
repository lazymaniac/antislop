use super::super::*;

impl App {
    /// The role the daemon knows for an agent entry. Only a planning-specialist
    /// family needs resolving; `None` means no run of it can be addressed, and
    /// callers must not fall back to the family key.
    pub(in crate::lean::tui) fn runtime_role(&self, key: &str) -> Option<String> {
        if !view::is_planning_family(key) {
            return Some(key.to_owned());
        }
        if let Some(details) = self.details.as_ref().filter(|details| details.key == key) {
            let displayed = details.displayed_run_role();
            if displayed.is_some() || details.selected_round.is_some() {
                return displayed.map(str::to_owned);
            }
        }
        self.newest_attempt_role(key)
    }

    /// The newest attempt of a family. The fetched sessions can predate it.
    pub(in crate::lean::tui) fn newest_attempt_role(&self, family: &str) -> Option<String> {
        self.view
            .planning_attempts
            .get(family)
            .map(|attempt| attempt.role.clone())
            .or_else(|| {
                self.workbench_sessions
                    .iter()
                    .rfind(|session| view::planning_family(&session.role) == Some(family))
                    .map(|session| session.role.clone())
            })
    }

    /// The turn of an exact specialist role, from the displayed run or the
    /// newest attempt.
    pub(in crate::lean::tui) fn specialist_run(&self, role: &str) -> Option<String> {
        self.details
            .as_ref()
            .filter(|details| details.displayed_run_role() == Some(role))
            .and_then(|details| details.task.as_ref()?["_run"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                self.view
                    .planning_attempts
                    .values()
                    .find(|attempt| attempt.role == role)
                    .map(|attempt| attempt.turn.clone())
            })
    }

    pub(in crate::lean::tui) fn notify_unaddressable(&mut self, key: &str) {
        let name = view::agent_name(key);
        let unloaded = self
            .details
            .as_ref()
            .is_some_and(|details| details.key == key && details.selected_round.is_some());
        self.notice = Some(if unloaded {
            format!("The selected {name} run is not loaded yet.")
        } else {
            format!("{name} has no recorded run to address yet.")
        });
    }

    pub(in crate::lean::tui) fn open_agent_comment(&mut self, key: &str) {
        match self.runtime_role(key) {
            Some(target) => self.open_comment_editor(target),
            None => self.notify_unaddressable(key),
        }
    }
}
