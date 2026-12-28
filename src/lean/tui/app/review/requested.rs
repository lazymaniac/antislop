//! What the daemon's events say about the review: that it changed, or that an
//! agent prepared one.

use super::super::super::input_owner::{InputKind, InputOwner};
use super::super::super::*;

const PREPARED: &str = "✓ a code review is prepared; /code-review opens it";

impl App {
    /// Reads the review again when the daemon says that it changed, and tells
    /// of one that an agent prepared.
    pub(in crate::lean::tui) fn follow_code_review(&mut self, events: &[Value]) {
        let changed = |event: &Value| event["kind"] == "code_review_progress";
        if events.iter().any(changed) {
            self.read_code_review();
            self.read_agent_findings();
        }
        self.follow_requested_review(events);
    }

    /// A request replayed from the history of an opened session is only
    /// announced; one made since may also open the screen.
    fn follow_requested_review(&mut self, events: &[Value]) {
        let Some(requested) = self.view.requested_review.as_ref() else {
            // A later page of the history can supersede what was announced.
            self.notice.take_if(|notice| *notice == PREPARED);
            return;
        };
        let screen = self.review.as_ref();
        let taken = screen.is_some_and(|screen| screen.has_taken(requested));
        let asked = |event: &&Value| event["kind"] == "code_review_requested";
        let mut asks = events.iter().filter(asked).peekable();
        if taken || asks.peek().is_none() {
            return;
        }
        if asks.any(|event| event["created_ms"].as_i64() >= Some(self.opened_ms)) {
            self.offer_requested_review();
        } else {
            self.notice = Some(PREPARED.into());
        }
    }

    /// Opens the screen unless that would cover something or take the keys
    /// meant for a draft.
    fn offer_requested_review(&mut self) {
        // A prompt waiting in the decision dock counts: its keys are the user's.
        let owner = self.input_owner(InputKind::Key);
        let free = matches!(owner, InputOwner::Navigation | InputOwner::Composer)
            && !self.native_focused()
            && self.input.text.is_empty()
            && !self.has_pending_images();
        if free {
            self.open_code_review();
        } else {
            self.notice = Some(PREPARED.into());
        }
    }
}
