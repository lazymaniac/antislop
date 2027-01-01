//! How the replies the Fix tab waits for change the screen.

use super::Confirm;
use crate::lean::tui::review::{Act, Failure, FindingText, FixReply, ReviewScreen};
use std::mem;

impl ReviewScreen {
    /// The texts of a finding go to whichever tab asked for them.
    pub(in crate::lean::tui::review) fn opened(
        &mut self,
        id: String,
        result: Result<FindingText, String>,
    ) {
        let fix = self.fix.detail.asked_for(&id);
        if fix {
            self.fix.detail.answered(id.clone(), result.clone());
        }
        if !fix || self.findings.detail.asked_for(&id) {
            self.findings.detail.answered(id, result);
        }
    }

    /// A started fix is done with once the list shows what it took, so that
    /// the same findings can be confirmed again.
    pub(in crate::lean::tui::review) fn release_started_fix(&mut self) {
        if matches!(&self.fix.confirm, Confirm::Started(sent) if *sent != self.marked_ids()) {
            self.fix.confirm = Confirm::Idle;
        }
    }

    pub(in crate::lean::tui::review) fn fix_replied(&mut self, reply: FixReply) -> Act {
        match reply {
            FixReply::Checked { request, result } => {
                self.fix.preview.answered(request, result);
                Act::None
            }
            FixReply::Started(result) => self.fix_started(result),
            FixReply::Rounds(result) => {
                self.fix.confirm = result.map_or_else(Confirm::Refused, |()| Confirm::Idle);
                Act::Read
            }
        }
    }

    /// A refused fix loads the preview again and says why. A lost reply may
    /// have started it, so the review is read too.
    fn fix_started(&mut self, result: Result<String, Failure>) -> Act {
        let Confirm::Sending(sent) = mem::take(&mut self.fix.confirm) else {
            return Act::None;
        };
        match result {
            Ok(_) => {
                self.fix.confirm = Confirm::Started(sent);
                self.fix.agents = None;
                Act::Read
            }
            Err(failure) => {
                self.fix.confirm = Confirm::Refused(failure.reason);
                self.fix.preview.forget();
                if failure.uncertain {
                    Act::Read
                } else {
                    Act::None
                }
            }
        }
    }
}
