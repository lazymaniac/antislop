//! What the daemon's events say about the review: that it changed, or that the
//! orchestrator started the one the user asked for.

use super::super::super::input_owner::{InputKind, InputOwner};
use super::super::super::*;
use super::{IN_NEW_SESSION, STARTED_ELSEWHERE};
use std::path::PathBuf;

const STARTED: &str = "✓ the code review started; /review opens it";

impl App {
    /// Reads the review again when the daemon says that it changed, and shows
    /// one that the orchestrator started since the session was opened.
    pub(in crate::lean::tui) fn follow_code_review(&mut self, events: &[Value]) {
        let changed = |event: &Value| event["kind"] == "code_review_progress";
        if events.iter().any(changed) {
            self.read_code_review();
            self.read_agent_findings();
        }
        let opened = Some(self.opened_ms);
        let started = |event: &&Value| {
            event["kind"] == "code_review_started" && event["created_ms"].as_i64() >= opened
        };
        if let Some(event) = events.iter().rfind(started) {
            self.show_asked_review(&event["payload"]["moved_to"]);
        }
    }

    /// Opens the screen on the running review, in the session made for it if
    /// there is one, unless that would cover something or take the keys meant
    /// for a draft.
    fn show_asked_review(&mut self, moved_to: &Value) {
        let free = self.free_for_review();
        let Some(session) = moved_to["conversation"].as_str() else {
            match free {
                true => self.open_code_review(),
                false => self.notice = Some(STARTED.into()),
            }
            return;
        };
        let project = PathBuf::from(moved_to["project"].as_str().unwrap_or_default());
        let daemon = self.active_conversation_key().daemon;
        self.add_to_project_list(&project, ConversationKey::new(&daemon, session));
        if !free {
            self.notice = Some(STARTED_ELSEWHERE.into());
            return;
        }
        self.open_created(&project, session.to_owned());
        self.open_code_review();
        if let Some(screen) = self.review.as_mut() {
            screen.hint = Some(IN_NEW_SESSION.into());
        }
    }

    /// A prompt waiting in the decision dock counts: its keys are the user's.
    fn free_for_review(&self) -> bool {
        let owner = self.input_owner(InputKind::Key);
        matches!(owner, InputOwner::Navigation | InputOwner::Composer)
            && !self.native_focused()
            && self.input.text.is_empty()
            && !self.has_pending_images()
    }
}
