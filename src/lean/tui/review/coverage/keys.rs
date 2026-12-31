//! What a key means on the coverage tab.

use super::{Coverage, Item, Line, STATES, Skipped};
use crate::lean::code_review::CheckStatus;
use crate::lean::tui::review::findings::flip;
use crate::lean::tui::review::findings::keys::type_filter;
use crate::lean::tui::review::movement::{is_chord, stepped, travel};
use crate::lean::tui::review::{Act, Held, ReviewScreen, Tab};
use crate::lean::tui::sanitize_single_line_paste;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl ReviewScreen {
    /// A key of the coverage tab; `None` leaves it to the screen.
    pub(in crate::lean::tui::review) fn coverage_key(&mut self, key: KeyEvent) -> Option<Act> {
        let filter = self.coverage.filter.clone();
        if !self.coverage.take_typed(key) {
            if is_chord(key) {
                return None;
            }
            match key.code {
                KeyCode::Char('r') => return self.read_again(),
                KeyCode::Enter => self.coverage_enter(),
                KeyCode::Char('g') => self.arrange(Coverage::regroup),
                KeyCode::Char('z') => self.arrange(Coverage::fold),
                code if self.coverage.browse(code) => {}
                _ => return None,
            }
        }
        if self.coverage.filter != filter {
            self.rebuild_coverage();
        }
        Some(Act::None)
    }

    fn arrange(&mut self, change: fn(&mut Coverage)) {
        self.coverage.open = None;
        change(&mut self.coverage);
        self.rebuild_coverage();
    }

    /// Repeats whichever of the tab's requests failed.
    fn read_again(&mut self) -> Option<Act> {
        if matches!(self.coverage.skipped, Skipped::Failed(_)) {
            self.coverage.skipped = Skipped::Unread;
            return Some(self.coverage.ask_skipped());
        }
        if self.coverage.files.retry() {
            return Some(Act::None);
        }
        let failed = self.findings.listing.failed.is_some();
        failed.then(|| self.load_findings())
    }

    /// Folds a group, opens the findings of a failed check or shows any other
    /// row in full.
    fn coverage_enter(&mut self) {
        if self.coverage.open.take().is_some() {
            return;
        }
        match self.coverage.current() {
            Some(Line::Group(_)) => self.arrange(Coverage::fold),
            Some(line) => match self.failed_check(line) {
                Some(check) => {
                    self.findings.show_only_check(&check);
                    self.show_tab(Tab::Findings);
                }
                None => self.coverage.open = Some(0),
            },
            None => {}
        }
    }

    pub(in crate::lean::tui::review) fn tap_coverage(&mut self, at: usize) {
        let again = self.coverage.at == at;
        self.coverage.place(at);
        if again || matches!(self.coverage.current(), Some(Line::Group(_))) {
            self.coverage_enter();
        }
    }

    fn failed_check(&self, line: Line) -> Option<String> {
        let (Held::Review(review), Line::Row(group, row)) = (&self.held, line) else {
            return None;
        };
        let (check, status) = match &self.coverage.index.groups[group].rows[row].item {
            Item::Check { at } => (&review.results[*at].check, review.results[*at].status),
            Item::InFile(found) => (&found.check, found.status),
            Item::Skipped(_) | Item::Summary => return None,
        };
        (status == CheckStatus::Failed).then(|| check.clone())
    }
}

impl Coverage {
    /// The open menu and the text filter take every key.
    fn take_typed(&mut self, key: KeyEvent) -> bool {
        if let Some(cursor) = self.menu {
            // Ctrl+R is not the menu's `r`, which resets the filter.
            if !key.modifiers.contains(KeyModifiers::CONTROL) {
                self.menu_key(cursor, key.code);
            }
        } else if self.searching {
            self.searching = type_filter(&mut self.filter.text, key);
        } else {
            return false;
        }
        true
    }

    fn menu_key(&mut self, cursor: usize, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('f' | 'q') => self.menu = None,
            KeyCode::Up | KeyCode::Char('k') => self.menu_step(false),
            KeyCode::Down | KeyCode::Char('j') => self.menu_step(true),
            KeyCode::Char(' ') | KeyCode::Enter => {
                flip(&mut self.filter.states, STATES[cursor]);
            }
            KeyCode::Char('r') => self.filter = Default::default(),
            _ => {}
        }
    }

    pub fn menu_step(&mut self, down: bool) {
        let cursor = self.menu;
        self.menu = cursor.map(|cursor| stepped(cursor, STATES.len(), down));
    }

    /// False for a key the list has no use for.
    fn browse(&mut self, code: KeyCode) -> bool {
        if let Some(lines) = travel(code, self.height) {
            self.vertical(lines);
            return true;
        }
        match code {
            KeyCode::Esc => return self.step_back(),
            KeyCode::Char('i') => self.show_row(),
            KeyCode::Char('f') => {
                self.open = None;
                self.menu = Some(0);
            }
            KeyCode::Char('/') => {
                self.open = None;
                self.searching = true;
            }
            _ => return false,
        }
        true
    }

    /// Shows the row of the cursor in full, or the list again. Enter does not
    /// do it for a failed check.
    fn show_row(&mut self) {
        if self.open.take().is_none() && matches!(self.current(), Some(Line::Row(..))) {
            self.open = Some(0);
        }
    }

    /// From a row shown in full to the list, then out of the filter.
    fn step_back(&mut self) -> bool {
        if self.open.take().is_none() {
            if self.filter.is_empty() {
                return false;
            }
            self.filter = Default::default();
        }
        true
    }

    pub fn paste(&mut self, text: &str) {
        if self.searching {
            let text = sanitize_single_line_paste(text);
            self.filter.text.insert_str(&text);
        }
    }
}
