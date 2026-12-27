//! What a key or a click on the review screen means.

use super::{Held, Hit, Kind, Requested, ReviewScreen, ScopeCheck, ScopeForm, Tab};
use crate::lean::code_review::Scope;
use crate::lean::store::ReviewState;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::time::{Duration, Instant};

/// A held Enter repeats sooner than this, even after the longest delay macOS
/// offers before the first repeat (1.8 s), and most terminals report each
/// repeat as a new press.
const HELD: Duration = Duration::from_millis(2000);
const RELEASE_ENTER: &str = "Release Enter for two seconds, then press it to start.";
const STILL_RUNNING: &str = "This review is still running; stop it before starting another.";

/// What the screen asks the daemon for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    None,
    /// The session's review, again.
    Read,
    Check {
        request: u64,
        scope: Scope,
    },
    Start {
        scope: Scope,
        commit: String,
    },
    /// The findings that changed after this revision and number.
    Load {
        after: (u64, u32),
    },
    /// The whole texts of a finding.
    Open {
        id: String,
    },
    Mark {
        request: u64,
        ids: Vec<String>,
        marked: bool,
    },
}

impl ReviewScreen {
    pub fn key(&mut self, key: KeyEvent, now: Instant, paused: bool) -> Act {
        self.hint = None;
        if self.on_findings()
            && let Some(act) = self.findings_key(key)
        {
            return act;
        }
        if key.code == KeyCode::Esc {
            self.back();
        } else if self.on_scope_step() {
            return self.scope_key(key, now);
        } else {
            self.tabs_key(key, paused);
        }
        Act::None
    }

    /// While a start is in flight no other scope may be checked or started.
    fn starting(&self) -> bool {
        matches!(self.check, ScopeCheck::Starting(_))
    }

    /// One level back: from a new scope to the review, then off the screen.
    /// A start in flight keeps its step.
    fn back(&mut self) {
        if self.renewing && !self.starting() && matches!(self.held, Held::Review(_)) {
            self.renewing = false;
            self.scroll = 0;
        } else {
            self.visible = false;
        }
    }

    fn scope_key(&mut self, key: KeyEvent, now: Instant) -> Act {
        // Enter is still noted then, to know later whether it was held.
        if self.starting() && key.code != KeyCode::Enter {
            return Act::None;
        }
        match key.code {
            KeyCode::Enter => return self.enter(key.kind, now),
            KeyCode::Up | KeyCode::PageUp => self.scroll_by(false),
            KeyCode::Down | KeyCode::PageDown => self.scroll_by(true),
            _ => self.edit(|form| form.key(key)),
        }
        Act::None
    }

    /// A change of the scope makes its check outdated.
    fn edit(&mut self, change: impl FnOnce(&mut ScopeForm)) {
        let before = self.form.scope();
        change(&mut self.form);
        self.follow_focus = true;
        if self.form.scope() != before {
            self.check = ScopeCheck::Unchecked;
        }
    }

    pub fn paste(&mut self, text: &str) {
        if self.on_findings() {
            self.findings.paste(text);
        } else if self.on_scope_step() && !self.starting() {
            self.edit(|form| form.paste(text));
        }
    }

    /// The scope step with the whole project chosen, checked at once. The key
    /// that accepted the offer counts as an Enter, so that a held one does not
    /// start the review.
    pub fn check_entire_project(&mut self, now: Instant) -> Act {
        if self.starting() {
            return Act::None;
        }
        self.unshown = None;
        self.renewing = true;
        self.scroll = 0;
        self.last_enter = Some(now);
        self.edit(|form| {
            form.kind = Kind::Project;
            form.focus = None;
        });
        self.begin_check()
    }

    /// The first Enter checks the scope, the second starts the review.
    fn enter(&mut self, kind: KeyEventKind, now: Instant) -> Act {
        if kind != KeyEventKind::Press {
            return Act::None;
        }
        let last = self.last_enter.replace(now);
        let held = last.is_some_and(|last| now.duration_since(last) < HELD);
        if held && matches!(self.check, ScopeCheck::Checked(_)) {
            self.hint = Some(RELEASE_ENTER.into());
            return Act::None;
        }
        self.confirm()
    }

    /// The next step: check the scope, or start what was checked.
    fn confirm(&mut self) -> Act {
        match self.check {
            ScopeCheck::Checked(_) => self.start(),
            ScopeCheck::Unchecked | ScopeCheck::Refused(_) => self.begin_check(),
            ScopeCheck::Checking(_) | ScopeCheck::Starting(_) => Act::None,
        }
    }

    /// Whether the form was already filled with this request or a later one.
    pub fn has_taken(&self, requested: &Requested) -> bool {
        requested.seq <= self.prepared
    }

    /// Puts a prepared scope on the form and asks for its check. Each request
    /// does so once, so a later visit keeps what the user made of the form.
    pub fn adopt(&mut self, requested: &Requested, paused: bool) -> Act {
        if self.has_taken(requested) || self.starting() {
            return Act::None;
        }
        self.prepared = requested.seq;
        self.form.fill(&requested.scope);
        self.check = ScopeCheck::Unchecked;
        // Before the first read, a review that still runs cannot be seen.
        if self.held == Held::Unread {
            self.unshown = Some(paused);
            return Act::None;
        }
        self.bring_up_form(paused)
    }

    /// Brings up the filled form and checks it. A review that still runs stays
    /// on screen instead, with the form behind `n`.
    pub(super) fn bring_up_form(&mut self, paused: bool) -> Act {
        if self.starting() {
            return Act::None;
        }
        if matches!(self.held, Held::Review(_)) {
            self.renew(paused);
            if !self.renewing {
                return Act::None;
            }
        }
        self.begin_check()
    }

    pub fn begin_check(&mut self) -> Act {
        self.checks += 1;
        self.check = ScopeCheck::Checking(self.checks);
        Act::Check {
            request: self.checks,
            scope: self.form.scope(),
        }
    }

    fn start(&mut self) -> Act {
        let ScopeCheck::Checked(preview) = std::mem::take(&mut self.check) else {
            return Act::None;
        };
        let commit = preview.commit.clone();
        self.check = ScopeCheck::Starting(preview);
        Act::Start {
            scope: self.form.scope(),
            commit,
        }
    }

    fn tabs_key(&mut self, key: KeyEvent, paused: bool) {
        let chord = KeyModifiers::CONTROL | KeyModifiers::ALT;
        if key.modifiers.intersects(chord) {
            return;
        }
        match key.code {
            KeyCode::Char('1') => self.show_tab(Tab::Findings),
            KeyCode::Char('2') => self.show_tab(Tab::Coverage),
            KeyCode::Char('3') => self.show_tab(Tab::Fix),
            KeyCode::Tab | KeyCode::Right => self.show_tab(Tab::ALL[(self.tab as usize + 1) % 3]),
            KeyCode::BackTab | KeyCode::Left => {
                self.show_tab(Tab::ALL[(self.tab as usize + 2) % 3]);
            }
            KeyCode::Char('n') => self.renew(paused),
            KeyCode::Up | KeyCode::PageUp => self.scroll_by(false),
            KeyCode::Down | KeyCode::PageDown => self.scroll_by(true),
            _ => {}
        }
    }

    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.scroll = 0;
        self.findings.menu = None;
        self.findings.searching = false;
    }

    fn renew(&mut self, paused: bool) {
        // A paused review is stored as running but does not run.
        let running = !paused
            && matches!(&self.held, Held::Review(review) if review.state == ReviewState::Running);
        if running || self.starting() {
            self.hint = Some(STILL_RUNNING.into());
            return;
        }
        self.renewing = true;
        self.check = ScopeCheck::Unchecked;
        self.scroll = 0;
    }

    /// The wheel.
    pub fn scroll_by(&mut self, down: bool) {
        if self.on_findings() {
            let lines = if down { 1 } else { -1 };
            match self.findings.menu.as_mut() {
                Some(menu) => menu.step(down),
                None => self.findings.vertical(lines),
            }
            return;
        }
        self.follow_focus = false;
        self.scroll = if down {
            self.scroll.saturating_add(1)
        } else {
            self.scroll.saturating_sub(1)
        };
    }

    pub fn click(&mut self, hit: Hit) -> Act {
        self.hint = None;
        match hit {
            Hit::Tab(tab) => self.show_tab(tab),
            _ if self.starting() => {}
            Hit::Field(field) => self.edit(|form| form.focus = field),
            Hit::Turn { back } => self.edit(|form| form.turn(back)),
            Hit::Start => return self.confirm(),
        }
        Act::None
    }
}
