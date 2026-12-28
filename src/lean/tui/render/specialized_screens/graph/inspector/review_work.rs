//! What the two agents at a desk of a code review work on.

use super::Preview;
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE};
use crate::lean::tui::view::{Agent, View, agent_name, capitalized, review_desk};

impl Preview<'_> {
    /// Whether `key` is an agent of a code review; it is told about then.
    pub(super) fn review_work(&mut self, view: &View, key: &str) -> bool {
        let Some((desk, _)) = review_desk(key) else {
            return false;
        };
        self.heading("What they do");
        let roles = [CHECK_ROLE, CONFIRM_ROLE].map(|prefix| format!("{prefix}{desk}"));
        let agents = roles
            .iter()
            .filter_map(|role| Some((role, view.agents.get(role)?)));
        for (role, agent) in agents {
            let name = capitalized(&agent_name(role));
            let (doing, style) = match (agent.running, activity(agent)) {
                (true, Some(activity)) => (activity, self.theme.text()),
                (true, None) => ("starts".to_owned(), self.theme.text()),
                (false, Some(activity)) => (format!("waits; last {activity}"), self.theme.dim()),
                (false, None) => ("waits".to_owned(), self.theme.dim()),
            };
            self.fragments([name.as_str(), ": ", doing.as_str()], style, usize::MAX);
        }
        true
    }
}

fn activity(agent: &Agent) -> Option<String> {
    let work = agent.review.as_ref()?;
    Some(format!("{} in {}", work.activity(), work.place))
}
