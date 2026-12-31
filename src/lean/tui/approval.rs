//! Who decides when an agent asks for permission.
//!
//! An approval request itself is not a surface here any more. It joins the
//! [`crate::lean::tui::decision_queue`] every waiting decision shares, and the
//! dock's head line is where the user answers it, so no card, banner or separate
//! shortcut is kept for the CLI's dialog.

use super::{App, ConversationKey, Update};
use crate::lean::daemon::{ConversationRequest, Request};
use crate::lean::store::{AUTOMATIC, AUTONOMOUS, SUPERVISED};

#[cfg(test)]
mod tests;

/// The narrowest key row that names the mode in full after its longest hint for
/// `Space`.
const FULL_HINT_FROM: u16 = 58;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ApprovalMode {
    #[default]
    Supervised,
    Autonomous,
    Automatic,
}

impl ApprovalMode {
    /// The mode the daemon calls `name`; the user decides in one unknown here.
    pub(super) fn from_name(name: &str) -> Self {
        match name {
            AUTONOMOUS => Self::Autonomous,
            AUTOMATIC => Self::Automatic,
            _ => Self::Supervised,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Supervised => SUPERVISED,
            Self::Autonomous => AUTONOMOUS,
            Self::Automatic => AUTOMATIC,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Supervised => Self::Autonomous,
            Self::Autonomous => Self::Automatic,
            Self::Automatic => Self::Supervised,
        }
    }

    /// What a key row `width` columns wide says of it.
    pub(super) fn hint(self, width: u16) -> &'static str {
        match (self, width >= FULL_HINT_FROM) {
            (Self::Supervised, true) => "A approval: you",
            (Self::Autonomous, true) => "A approval: orchestrator",
            (Self::Automatic, true) => "A approval: automatic",
            (Self::Supervised, false) => "A: you",
            (Self::Autonomous, false) => "A: orch",
            (Self::Automatic, false) => "A: auto",
        }
    }

    fn explained(self) -> &'static str {
        match self {
            Self::Supervised => "Approvals: you decide what agents may do",
            Self::Autonomous => "Approvals: the orchestrator decides, you can overrule",
            Self::Automatic => "Approvals: automatic one-time permissions",
        }
    }
}

impl App {
    /// Asks the daemon for the mode after the current one. A press before its
    /// reply does nothing, because the mode it would start from is not known.
    pub(super) fn next_approval_mode(&mut self) {
        let conversation = self.active_conversation_key();
        if !self.approval_changes.insert(conversation.clone()) {
            return;
        }
        let mode = self.view.approval_mode.next();
        let request = Request::Conversation(ConversationRequest::SetApprovalMode {
            conversation: self.conversation.clone(),
            mode: mode.name().into(),
        });
        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let result = client.call(&request);
            let _ = updates.send(Update::ApprovalMode {
                conversation,
                mode,
                result: result.map(drop).map_err(|error| error.to_string()),
            });
        });
    }

    pub(super) fn apply_approval_mode(
        &mut self,
        conversation: ConversationKey,
        mode: ApprovalMode,
        result: Result<(), String>,
    ) {
        self.approval_changes.remove(&conversation);
        if conversation != self.active_conversation_key() {
            return;
        }
        self.notice = Some(match result {
            Ok(()) => {
                self.view.approval_mode = mode;
                mode.explained().into()
            }
            Err(error) => format!("✗ {error}"),
        });
    }
}
