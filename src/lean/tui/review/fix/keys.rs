//! What a key means on the Fix tab.

use super::{Bulk, Confirm, FixButton, FixLine, ReviewScreen};
use crate::lean::tui::review::Act;
use crate::lean::tui::review::movement::{is_chord, travel};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

const OBSERVER: &str = "An observer cannot create a fix plan.";
const NO_FIX: &str = "No fix was started yet.";
const SESSION_GONE: &str = "The session of this fix was deleted.";

impl ReviewScreen {
    /// A key of the Fix tab; `None` leaves it to the screen.
    pub(in crate::lean::tui::review) fn fix_key(&mut self, key: KeyEvent) -> Option<Act> {
        if is_chord(key) {
            return None;
        }
        if self.fix.detail.open && self.fix_detail_key(key.code) {
            return Some(Act::None);
        }
        let act = match key.code {
            KeyCode::Char(' ') => self.fix_space(),
            KeyCode::Enter if key.kind == KeyEventKind::Press => self.fix_enter(),
            KeyCode::Enter => Act::None,
            KeyCode::Char('t') if self.fix_rounds().is_none() => Act::ChooseFixAgents,
            KeyCode::Char('a') => self.turn_plan_approval(),
            KeyCode::Char('x') => self.end_rounds(),
            KeyCode::Char('p') => self.open_fix_session(),
            KeyCode::Char('r') => return self.fix_retry(),
            code => {
                self.fix_vertical(travel(code, self.fix.height)?);
                Act::None
            }
        };
        Some(act)
    }

    /// The opened finding scrolls in place of the list.
    fn fix_detail_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Esc => self.fix.detail.close(),
            KeyCode::Enter => self.fix.detail.failed = None,
            _ => return false,
        }
        true
    }

    /// Scrolls the opened finding, or moves in the list; the wheel does too.
    pub(in crate::lean::tui::review) fn fix_vertical(&mut self, by: isize) {
        if self.fix.detail.open {
            self.fix.detail.scroll = self.fix.detail.scroll.saturating_add_signed(by);
            return;
        }
        let lines = self.fix_lines();
        let stops: Vec<usize> = (0..lines.len())
            .filter(|&at| self.is_stop(lines[at]))
            .collect();
        let at = self.fix_cursor(&lines);
        let held = at.and_then(|at| stops.iter().position(|stop| *stop == at));
        let next = match held {
            Some(held) => held.saturating_add_signed(by),
            None if by < 0 => stops.len(),
            None => 0,
        };
        let next = stops.get(next.min(stops.len().saturating_sub(1)));
        match next.filter(|stop| Some(**stop) != at) {
            Some(&stop) => self.place_fix(&lines, stop),
            None => self.scroll_fix(by),
        }
    }

    /// Past the first or last row the cursor stays and the text scrolls on.
    fn scroll_fix(&mut self, by: isize) {
        self.fix.top = self.fix.top.saturating_add_signed(by);
        self.fix.free = true;
    }

    fn fix_space(&mut self) -> Act {
        if let Some(bulk) = self.bulk_at_cursor() {
            return self.mark_bulk(bulk);
        }
        let Some(id) = self.finding_at_cursor().map(|finding| finding.id.clone()) else {
            return Act::None;
        };
        self.mark(|findings| Ok(findings.toggle(id)))
    }

    fn fix_enter(&mut self) -> Act {
        let lines = self.fix_lines();
        let Some(at) = self.fix_cursor(&lines) else {
            return Act::None;
        };
        self.place_fix(&lines, at);
        match lines[at] {
            FixLine::Button => return self.confirm_fix(),
            FixLine::Bulk(bulk, _) => return self.mark_bulk(bulk),
            _ => {}
        }
        self.fix.detail.open = true;
        self.fix.detail.failed = None;
        Act::None
    }

    /// A line that marks many findings is a button, which one tap presses.
    pub(in crate::lean::tui::review) fn tap_fix(&mut self, at: usize) -> Act {
        let lines = self.fix_lines();
        let Some(line) = lines.get(at) else {
            return Act::None;
        };
        let pressed = self.fix_cursor(&lines) == Some(at);
        self.place_fix(&lines, at);
        match pressed || matches!(line, FixLine::Bulk(..)) {
            true => self.fix_enter(),
            false => Act::None,
        }
    }

    pub fn bulk_at_cursor(&self) -> Option<Bulk> {
        let lines = self.fix_lines();
        match lines[self.fix_cursor(&lines)?] {
            FixLine::Bulk(bulk, _) => Some(bulk),
            _ => None,
        }
    }

    pub(in crate::lean::tui::review) fn tap_fix_mark(&mut self, at: usize) -> Act {
        let lines = self.fix_lines();
        if at >= lines.len() {
            return Act::None;
        }
        self.place_fix(&lines, at);
        self.fix_space()
    }

    /// A click on the button does what Enter does there.
    pub(in crate::lean::tui::review) fn click_fix(&mut self) -> Act {
        let lines = self.fix_lines();
        if let Some(at) = lines.iter().position(|line| *line == FixLine::Button) {
            self.place_fix(&lines, at);
        }
        self.confirm_fix()
    }

    fn confirm_fix(&mut self) -> Act {
        let act = match self.fix_button() {
            FixButton::Offer(shown) => Act::Fix {
                token: shown.token.clone(),
                agents: self.fix_agents().unwrap_or_default(),
            },
            FixButton::Queue(_) => Act::Rounds(Some(self.wanted_rounds())),
            _ => return Act::None,
        };
        if self.observer {
            self.hint = Some(OBSERVER.into());
            return Act::None;
        }
        self.fix.confirm = Confirm::Sending(self.marked_ids());
        act
    }

    /// The session of the fix under the cursor, or the newest one from the new
    /// selection.
    fn open_fix_session(&mut self) -> Act {
        let started = self
            .finding_at_cursor()
            .filter(|finding| finding.outcome.is_some() && !self.findings.marks.shown(finding));
        let fix = match started {
            Some(finding) => finding.fix.as_ref().ok_or(SESSION_GONE),
            None => {
                let rows = self.findings.listing.rows.iter();
                let fixes = rows.filter_map(|row| row.fix.as_ref());
                fixes.max_by_key(|fix| fix.order).ok_or(NO_FIX)
            }
        };
        match fix {
            Ok(fix) => Act::OpenFix(fix.conversation.clone()),
            Err(reason) => {
                self.hint = Some(reason.into());
                Act::None
            }
        }
    }

    /// Repeats whichever of the tab's requests failed.
    fn fix_retry(&mut self) -> Option<Act> {
        if self.findings.listing.failed.is_some() {
            return Some(self.load_findings());
        }
        let failed = matches!(self.fix.preview.answer, Some(Err(_)));
        failed.then(|| {
            self.fix.preview.forget();
            Act::None
        })
    }
}
