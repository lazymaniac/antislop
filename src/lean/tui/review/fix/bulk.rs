//! Marking many findings at once from the Fix tab, by how severe they are.

use super::{Cursor, FixLine, ReviewScreen};
use crate::lean::code_review::{Origin, Severity};
use crate::lean::tui::review::{Act, Finding};

/// Which findings one line of the tab marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bulk {
    /// This severe or worse, without those of the size rules: there are many of
    /// them, and each asks to restructure code that works.
    From(Severity),
    Everything,
}

impl Bulk {
    fn takes(self, finding: &Finding) -> bool {
        finding.markable()
            && match self {
                Self::From(least) => {
                    finding.severity <= least && finding.origin != Origin::Measured
                }
                Self::Everything => true,
            }
    }
}

impl ReviewScreen {
    /// One line for each choice that marks more than the one before it.
    pub(super) fn bulk_lines(&self) -> Vec<FixLine> {
        let rows = &self.findings.listing.rows;
        let choices = Severity::ALL.map(Bulk::From).into_iter();
        let mut lines = Vec::new();
        let mut most = 0;
        for bulk in choices.chain([Bulk::Everything]) {
            let count = rows.iter().filter(|row| bulk.takes(row)).count() as u64;
            if count > most {
                lines.push(FixLine::Bulk(bulk, count));
                most = count;
            }
        }
        lines
    }

    /// Marks what the line names. The cursor then waits for the button.
    pub(super) fn mark_bulk(&mut self, bulk: Bulk) -> Act {
        self.fix.cursor = Cursor::Button;
        self.mark(|findings| findings.mark_where(|finding| bulk.takes(finding)))
    }
}
