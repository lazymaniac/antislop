//! What a tap or click on a line of a tab means: the first one moves the cursor
//! there, the next one does what Enter does. A group folds at once.

use super::{Act, Findings, Hit, ReviewScreen};
use ratatui::layout::Position;

impl ReviewScreen {
    /// The button went down. A line waits until it goes up in the same place,
    /// so that dragging selects the text of the line.
    pub fn press(&mut self, at: Position) -> Act {
        self.pressed = None;
        match self.hit(at.x, at.y) {
            Some(Hit::Line(_) | Hit::Mark(_)) => self.pressed = Some(at),
            Some(hit) => return self.click(hit),
            None => {}
        }
        Act::None
    }

    pub fn release(&mut self, at: Position) -> Act {
        let tapped = self.pressed.take() == Some(at);
        let hit = self.hit(at.x, at.y).filter(|_| tapped);
        hit.map_or(Act::None, |hit| self.click(hit))
    }

    pub(super) fn tap_line(&mut self, at: usize) -> Act {
        if self.on_findings() {
            self.findings.tap(at);
        } else if self.on_coverage() {
            self.tap_coverage(at);
        } else if self.on_fix() {
            return self.tap_fix(at);
        }
        Act::None
    }

    /// Marks or unmarks what the line holds.
    pub(super) fn tap_mark(&mut self, at: usize) -> Act {
        if self.on_findings() {
            self.findings.go_to_line(at);
            self.mark(Findings::mark_cursor)
        } else if self.on_fix() {
            self.tap_fix_mark(at)
        } else {
            Act::None
        }
    }
}
