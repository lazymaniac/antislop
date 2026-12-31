//! What a key means on the findings tab.

use super::Findings;
use crate::lean::tui::review::movement::{is_chord, travel};
use crate::lean::tui::review::{Act, ReviewScreen};
use crate::lean::tui::{InputBuffer, sanitize_single_line_paste};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const OBSERVER: &str = "An observer cannot mark.";

impl ReviewScreen {
    /// A key of the findings tab; `None` leaves it to the screen.
    pub(in crate::lean::tui::review) fn findings_key(&mut self, key: KeyEvent) -> Option<Act> {
        if self.findings.take_typed(key) {
            return Some(Act::None);
        }
        if is_chord(key) {
            return None;
        }
        match key.code {
            KeyCode::Char(' ') => Some(self.mark(Findings::mark_cursor)),
            KeyCode::Char('a') => Some(self.mark(Findings::mark_shown)),
            KeyCode::Char('r') if self.findings.listing.failed.is_some() => {
                Some(self.load_findings())
            }
            code => self.findings.browse(code).then_some(Act::None),
        }
    }

    pub(in crate::lean::tui::review) fn mark(
        &mut self,
        change: impl FnOnce(&mut Findings) -> Result<Act, String>,
    ) -> Act {
        if self.observer {
            self.hint = Some(OBSERVER.into());
            return Act::None;
        }
        let act = change(&mut self.findings).unwrap_or_else(|reason| {
            self.hint = Some(reason);
            Act::None
        });
        if matches!(act, Act::Mark { .. }) {
            self.fix.preview.forget();
            self.fix.forget_refusal();
        }
        act
    }
}

impl Findings {
    /// The open menu and the text filter take every key.
    fn take_typed(&mut self, key: KeyEvent) -> bool {
        let before = self.filter.clone();
        if let Some(menu) = self.menu.as_mut() {
            // Ctrl+R is not the menu's `r`, which resets the filter.
            let chord = key.modifiers.contains(KeyModifiers::CONTROL);
            if !chord && !menu.key(key.code, &mut self.filter) {
                self.menu = None;
            }
        } else if self.searching {
            self.searching = type_filter(&mut self.filter.text, key);
        } else {
            return false;
        }
        if self.filter != before {
            self.rebuild();
        }
        true
    }

    pub fn paste(&mut self, text: &str) {
        if self.searching {
            let text = sanitize_single_line_paste(text);
            self.filter.text.insert_str(&text);
            self.rebuild();
        }
    }

    /// False for a key the list has no use for.
    fn browse(&mut self, code: KeyCode) -> bool {
        if let Some(lines) = travel(code, self.height) {
            self.vertical(lines);
            return true;
        }
        match code {
            KeyCode::Esc => self.step_back(),
            KeyCode::Tab | KeyCode::BackTab => self.switch_pane(),
            KeyCode::Left | KeyCode::Right => self.walk(code == KeyCode::Right),
            _ => self.command(code),
        }
    }

    fn command(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Enter => self.enter(),
            KeyCode::Char('g') => self.regroup(),
            KeyCode::Char('z') => self.fold(),
            KeyCode::Char('f') => self.open_menu(),
            KeyCode::Char('/') => {
                self.detail.close();
                self.searching = true;
            }
            _ => return false,
        }
        true
    }

    /// From the detail to the list, then out of the text and check filters.
    fn step_back(&mut self) -> bool {
        if self.reading() {
            self.detail.close();
        } else if !self.filter.text.is_empty() || !self.filter.checks.is_empty() {
            self.filter.text.clear();
            self.filter.checks.clear();
            self.rebuild();
        } else {
            return false;
        }
        true
    }

    fn switch_pane(&mut self) -> bool {
        let beside = self.wide && !self.index.lines.is_empty();
        if beside {
            // A group line has no detail to scroll.
            self.detail.focus = !self.detail.focus && self.current().is_some();
        }
        beside
    }

    fn walk(&mut self, down: bool) -> bool {
        let reading = self.reading();
        if reading {
            self.step(down);
        }
        reading
    }

    /// Scrolls the detail or moves in the list; the wheel does the same.
    pub fn vertical(&mut self, lines: isize) {
        if self.reading() {
            self.detail.scroll = self.detail.scroll.saturating_add_signed(lines);
        } else {
            self.move_by(lines);
        }
    }

    /// The keys go back from the detail to the list with the cursor.
    pub(in crate::lean::tui::review) fn go_to_line(&mut self, at: usize) {
        self.detail.focus = false;
        self.place(at);
    }

    pub(in crate::lean::tui::review) fn tap(&mut self, at: usize) {
        let again = self.at == at && !self.reading();
        self.go_to_line(at);
        if again || self.current_group().is_some() {
            self.enter();
        }
    }

    fn enter(&mut self) {
        if self.current_group().is_some() {
            self.fold();
        } else if self.current().is_some() {
            self.detail.open = true;
            self.detail.focus = self.wide;
            self.detail.failed = None;
        }
    }
}

/// A key of a text filter; false once it is left.
pub(in crate::lean::tui::review) fn type_filter(text: &mut InputBuffer, key: KeyEvent) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Enter => return false,
        KeyCode::Esc => {
            text.clear();
            return false;
        }
        // Ctrl+J is a newline, which a one-line filter cannot hold.
        KeyCode::Char('j') if control => {}
        _ => text.edit_key(key),
    }
    true
}
