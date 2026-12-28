//! The findings of the review agent whose details are open.

use super::super::super::details::AgentFinding;
use super::super::super::review::daemon;
use super::super::super::view::review_desk;
use super::super::super::*;

impl App {
    /// Reads the findings of the shown agent; does nothing for one that takes
    /// no part in a code review.
    pub(in crate::lean::tui) fn read_agent_findings(&mut self) {
        let Some(details) = self.details.as_mut() else {
            return;
        };
        if review_desk(&details.key).is_none() || !details.found.ask() {
            return;
        }
        let role = details.key.clone();
        let client = self.client.clone();
        let conversation = self.active_conversation_key();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let result = daemon::agent_findings(&client, &conversation.conversation, &role);
            let _ = updates.send(Update::AgentFindings {
                conversation,
                role,
                result,
            });
        });
    }

    pub(in crate::lean::tui) fn apply_agent_findings(
        &mut self,
        conversation: ConversationKey,
        role: String,
        result: std::result::Result<Vec<AgentFinding>, String>,
    ) {
        let active = conversation == self.active_conversation_key();
        let shown = self.details.as_mut().filter(|_| active);
        let again = match shown.filter(|details| details.key == role) {
            Some(details) => details.found.answered(result),
            None => {
                let saved = self.detail_states.get_mut(&(conversation, role));
                saved.is_some_and(|details| details.found.answered(result))
            }
        };
        if again {
            self.read_agent_findings();
        }
    }

    /// Opens the review screen on the finding selected in an agent's summary.
    pub(in crate::lean::tui) fn open_selected_finding(&mut self) -> bool {
        let details = self.details.as_ref();
        let selected = details.filter(|details| details.shows_findings());
        let Some(id) = selected.and_then(|details| details.found.selected()) else {
            return false;
        };
        let id = id.to_owned();
        self.open_code_review();
        if let Some(review) = self.review.as_mut() {
            review.show_finding(id);
        }
        self.follow_review();
        true
    }
}
