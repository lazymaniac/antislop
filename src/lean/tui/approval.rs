//! The one approval command the frontend still sends: who decides.
//!
//! An approval request itself is not a surface here any more. It joins the
//! [`crate::lean::tui::decision_queue`] every waiting decision shares, and the
//! dock's head line is where the user answers it, so no card, banner or separate
//! shortcut is kept for the CLI's dialog.

impl super::App {
    pub(super) fn set_approval_mode(&mut self, mode: &str) {
        let mode = mode.to_owned();
        self.send_command(None, |conversation| {
            crate::lean::daemon::Request::Conversation(
                crate::lean::daemon::ConversationRequest::SetApprovalMode { conversation, mode },
            )
        });
    }
}
