//! Marks sent to the daemon and not yet answered. They show as wanted and are
//! gone again when the daemon refuses them.

use super::Finding;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct MarkRequest {
    request: u64,
    pub ids: BTreeSet<String>,
    pub marked: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    /// The oldest first.
    pending: Vec<MarkRequest>,
    sent: u64,
}

impl Marks {
    pub fn shown(&self, finding: &Finding) -> bool {
        let asked = self.pending.iter().rev();
        let mut asked = asked.filter(|request| request.ids.contains(&finding.id));
        asked
            .next()
            .map_or(finding.marked, |request| request.marked)
    }

    /// Notes a request and returns its number.
    pub fn send(&mut self, ids: &[String], marked: bool) -> u64 {
        self.sent += 1;
        self.pending.push(MarkRequest {
            request: self.sent,
            ids: ids.iter().cloned().collect(),
            marked,
        });
        self.sent
    }

    /// Whether every request was answered.
    pub fn all_answered(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn take(&mut self, request: u64) -> Option<MarkRequest> {
        let at = self.pending.iter().position(|it| it.request == request)?;
        Some(self.pending.remove(at))
    }
}
