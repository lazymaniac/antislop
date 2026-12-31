//! What a tap or click on a line of a tab means: the first one moves the cursor
//! there, the next one does what Enter does. A group folds at once.

use super::fix::Cursor;
use super::{Act, Findings, Hit, ReviewScreen, coverage, findings};
use ratatui::layout::Position;

/// What the button went down on. A line is known by what it is about, for the
/// list may be read again and move while a finger is down.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pressed {
    at: Position,
    checkbox: bool,
    line: Line,
}

#[derive(Debug, Clone, PartialEq)]
enum Line {
    Findings(findings::Key),
    Coverage(coverage::Key),
    Fix(Cursor),
}

impl ReviewScreen {
    /// The button went down. A line waits until it goes up in the same place,
    /// so that dragging selects the text of the line.
    pub fn press(&mut self, at: Position) -> Act {
        self.pressed = self.line_under(at);
        match self.hit(at.x, at.y) {
            Some(Hit::Line(_) | Hit::Mark(_)) | None => Act::None,
            Some(hit) => self.click(hit),
        }
    }

    pub fn release(&mut self, at: Position) -> Act {
        let pressed = self.pressed.take();
        let hit = self.hit(at.x, at.y);
        let hit = hit.filter(|_| pressed.is_some() && pressed == self.line_under(at));
        hit.map_or(Act::None, |hit| self.click(hit))
    }

    fn line_under(&self, at: Position) -> Option<Pressed> {
        let (line, checkbox) = match self.hit(at.x, at.y)? {
            Hit::Line(line) => (line, false),
            Hit::Mark(line) => (line, true),
            _ => return None,
        };
        let line = if self.on_findings() {
            Line::Findings(self.findings.key_at(line)?)
        } else if self.on_coverage() {
            Line::Coverage(self.coverage.key_at(line)?)
        } else {
            Line::Fix(self.cursor_on(*self.fix_lines().get(line)?))
        };
        Some(Pressed { at, checkbox, line })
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
