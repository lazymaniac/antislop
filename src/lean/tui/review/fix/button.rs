//! What the button of the Fix tab does for the marked findings.

use super::{Confirm, ReviewScreen};
use crate::lean::tui::review::{FixCheck, FixShown};

/// What stands where the button is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FixButton<'a> {
    /// The preview of the marks is not here yet.
    Checking,
    Offer(&'a FixShown),
    /// More than one fix can take, or a fix still runs: they wait for their
    /// round.
    Queue(&'a FixShown),
    /// The marked findings are fixed in rounds.
    Rounds,
    Sending,
    Started,
    /// An earlier fix in the session is not finished.
    Running,
    /// No marked finding is on this branch, where the fix would start.
    NoneOn(&'a str),
    /// Why no fix can start in the repository.
    Blocked(&'a str),
    /// Why the preview could not be read.
    Failed(&'a str),
}

impl ReviewScreen {
    pub fn fix_button(&self) -> FixButton<'_> {
        let marked = self.marked_ids();
        match &self.fix.confirm {
            Confirm::Sending(_) => return FixButton::Sending,
            Confirm::Started(sent) if *sent == marked => return FixButton::Started,
            _ if self.fix_rounds().is_some() => return FixButton::Rounds,
            _ => {}
        }
        let running = self.fix_running();
        let least = if running { 1 } else { 2 };
        match self.fix.preview.current(&marked) {
            Some(Ok(FixCheck::Shown(shown))) if shown.rounds >= least => FixButton::Queue(shown),
            _ if running => FixButton::Running,
            None => FixButton::Checking,
            Some(Err(reason)) => FixButton::Failed(reason),
            Some(Ok(FixCheck::Blocked { blocked })) => FixButton::Blocked(blocked),
            Some(Ok(FixCheck::Shown(shown))) if shown.fixes == 0 => FixButton::NoneOn(&shown.start),
            Some(Ok(FixCheck::Shown(shown))) => FixButton::Offer(shown),
        }
    }
}
