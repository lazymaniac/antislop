//! What a key or a click on the review screen means.

use super::movement::is_chord;
use super::{Asked, Held, Hit, Requested, ReviewScreen, ScopeCheck, ScopeForm, Tab};
use crate::lean::code_review::{Choices, Offered, Scope, Topic};
use crate::lean::tasks::AgentSet;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::mem;
use std::time::{Duration, Instant};

/// A held Enter repeats sooner than this, even after the longest delay macOS
/// offers before the first repeat (1.8 s), and most terminals report each
/// repeat as a new press.
const HELD: Duration = Duration::from_millis(2000);
/// Rows of the form that Page Up and Page Down scroll by.
const PAGE: isize = 10;
const RELEASE_ENTER: &str = "Release Enter for two seconds, then press it to start.";
const STILL_RUNNING: &str = "This review is still running; stop it before starting another.";
const OBSERVER: &str = "An observer cannot stop, continue or change a review.";

/// What the screen asks the daemon for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    None,
    /// The session's review, again.
    Read,
    Check {
        request: u64,
        scope: Scope,
        topic: Topic,
    },
    /// What a field of the scope can be chosen from.
    Suggest(Offered),
    Start {
        scope: Scope,
        commit: String,
        choices: Choices,
    },
    /// Changes how the held review goes on.
    Choose(Choices),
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
    /// The files the review left out.
    Skipped,
    /// The reviewed files that the filter wants.
    Files(Asked),
    /// The checks of one of them.
    FileChecks {
        path: String,
        asked: Asked,
    },
    /// Stops this review, not the session's other work.
    Stop,
    Continue,
    /// What a fix of the marked findings would take.
    PreviewFix {
        request: u64,
    },
    Fix {
        token: String,
        agents: AgentSet,
    },
    /// Who works on the fix.
    ChooseFixAgents,
    /// Shows the session of a fix in place of the screen.
    OpenFix(String),
}

impl ReviewScreen {
    pub fn key(&mut self, key: KeyEvent, now: Instant, paused: bool) -> Act {
        self.hint = None;
        if let Some(act) = self.tab_key(key) {
            return act;
        }
        if !self.on_scope_step()
            && let Some(act) = self.run_key(key).or_else(|| self.choice_key(key))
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

    /// The keys of the shown tab; `None` leaves the key to the screen.
    fn tab_key(&mut self, key: KeyEvent) -> Option<Act> {
        if self.on_findings() {
            self.findings_key(key)
        } else if self.on_coverage() {
            self.coverage_key(key)
        } else if self.on_fix() {
            self.fix_key(key)
        } else {
            None
        }
    }

    /// Ctrl+X and Ctrl+R of a held review. The daemon decides what it allows.
    fn run_key(&mut self, key: KeyEvent) -> Option<Act> {
        if key.modifiers != KeyModifiers::CONTROL || key.kind != KeyEventKind::Press {
            return None;
        }
        let act = match key.code {
            KeyCode::Char('x') => Act::Stop,
            KeyCode::Char('r') => Act::Continue,
            _ => return None,
        };
        if self.observer {
            self.hint = Some(OBSERVER.into());
        } else if !mem::replace(&mut self.controlling, true) {
            return Some(act);
        }
        Some(Act::None)
    }

    /// The keys that change how the held review goes on.
    fn choice_key(&mut self, key: KeyEvent) -> Option<Act> {
        let more = match key.code {
            _ if is_chord(key) => return None,
            KeyCode::Char('+' | '=') => Some(true),
            KeyCode::Char('-') => Some(false),
            KeyCode::Char('s') => None,
            _ => return None,
        };
        if self.observer {
            self.hint = Some(OBSERVER.into());
            return Some(Act::None);
        }
        Some(self.choose(|choices| match more {
            Some(more) => choices.stepped(more),
            None => Choices {
                trifles: !choices.trifles,
                ..choices
            },
        }))
    }

    /// While a start is in flight no other scope may be checked or started.
    fn starting(&self) -> bool {
        matches!(self.check, ScopeCheck::Starting(_))
    }

    /// One level back: out of the menu of a field, from a new scope to the
    /// review, then off the screen.
    /// A start in flight keeps its step.
    fn back(&mut self) {
        if self.on_scope_step() && self.form.choosing() {
            self.form.suggest.open = false;
        } else if self.renewing && !self.starting() && matches!(self.held, Held::Review(_)) {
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
            KeyCode::Up => self.move_by_one(false),
            KeyCode::Down => self.move_by_one(true),
            KeyCode::PageUp | KeyCode::PageDown => self.page(key.code == KeyCode::PageDown),
            _ => self.edit(|form| form.key(key)),
        }
        Act::None
    }

    /// Below the last and above the first field the arrows scroll.
    fn move_by_one(&mut self, down: bool) {
        self.follow_focus = true;
        if !self.form.move_by_one(down) {
            self.scroll_form(if down { 1 } else { -1 });
        }
    }

    fn page(&mut self, down: bool) {
        if self.form.choosing() {
            self.form.suggest.page(down);
        } else {
            self.scroll_form(if down { PAGE } else { -PAGE });
        }
    }

    fn scroll_form(&mut self, lines: isize) {
        self.follow_focus = false;
        self.scroll = self.scroll.saturating_add_signed(lines);
    }

    /// Another scope or topic makes the check outdated.
    fn edit(&mut self, change: impl FnOnce(&mut ScopeForm)) {
        let before = (self.form.scope(), self.form.topic);
        change(&mut self.form);
        self.follow_focus = true;
        if (self.form.scope(), self.form.topic) != before {
            self.check = ScopeCheck::Unchecked;
        }
    }

    pub fn paste(&mut self, text: &str) {
        if self.on_findings() {
            self.findings.paste(text);
        } else if self.on_coverage() {
            self.coverage.paste(text);
            self.rebuild_coverage();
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
        self.edit(|form| form.fill(&Scope::Project, Topic::Quality));
        self.begin_check()
    }

    /// Checks the whole project for a security review at once, unless the
    /// screen already shows one. As with an accepted offer, a held Enter does
    /// not start it.
    pub fn look_for_security(&mut self, now: Instant, paused: bool) -> Act {
        if self.topic().includes_security() || self.starting() {
            return Act::None;
        }
        self.last_enter = Some(now);
        self.edit(|form| form.fill(&Scope::Project, Topic::Security));
        self.bring_up_once_read(paused)
    }

    /// What the review on screen looks for, or the one on the form.
    fn topic(&self) -> Topic {
        match &self.held {
            Held::Review(review) if !self.renewing => review.topic(),
            _ => self.form.topic,
        }
    }

    /// Before the first read, a review that the session holds cannot be seen.
    fn bring_up_once_read(&mut self, paused: bool) -> Act {
        if self.held == Held::Unread {
            self.unshown = Some(paused);
            return Act::None;
        }
        self.bring_up_form(paused)
    }

    /// Enter takes the entry of an open menu. Else the first one checks the
    /// scope and the second starts the review.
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
        if !self.starting() && self.form.choosing() {
            let mut taken = false;
            self.edit(|form| taken = form.take_entry());
            if taken {
                return Act::None;
            }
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
        self.form.fill(&requested.scope, Topic::Quality);
        self.check = ScopeCheck::Unchecked;
        self.bring_up_once_read(paused)
    }

    /// Brings up the filled form and checks it. A review that still runs stays
    /// on screen instead, with the form behind `n`.
    pub(super) fn bring_up_form(&mut self, paused: bool) -> Act {
        if self.starting() {
            return Act::None;
        }
        if let Held::Review(review) = &self.held {
            // The security review was asked for before it was known that the
            // session holds one.
            if review.topic().includes_security() && self.form.topic == Topic::Security {
                return Act::None;
            }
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
            topic: self.form.topic,
        }
    }

    fn start(&mut self) -> Act {
        let ScopeCheck::Checked(preview) = mem::take(&mut self.check) else {
            return Act::None;
        };
        let commit = preview.commit.clone();
        self.check = ScopeCheck::Starting(preview);
        Act::Start {
            scope: self.form.scope(),
            commit,
            choices: self.form.choices(),
        }
    }

    fn tabs_key(&mut self, key: KeyEvent, paused: bool) {
        if is_chord(key) {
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
            KeyCode::Char('n') => self.renew_same(paused),
            _ => {}
        }
    }

    pub(super) fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.scroll = 0;
        self.findings.menu = None;
        self.findings.searching = false;
        self.coverage.menu = None;
        self.coverage.searching = false;
        self.coverage.open = None;
        self.reopen_fix();
    }

    /// Another review like the held one.
    fn renew_same(&mut self, paused: bool) {
        let topic = self.topic();
        self.edit(|form| form.topic = topic);
        self.renew(paused);
    }

    fn renew(&mut self, paused: bool) {
        let running = matches!(&self.held, Held::Review(review) if review.runs(paused));
        if running || self.starting() {
            self.hint = Some(STILL_RUNNING.into());
            return;
        }
        self.renewing = true;
        self.form.suggest.forget_all();
        self.check = ScopeCheck::Unchecked;
        self.scroll = 0;
    }

    /// The wheel.
    pub fn scroll_by(&mut self, down: bool) {
        let lines = if down { 1 } else { -1 };
        if self.on_findings() {
            match self.findings.menu.as_mut() {
                Some(menu) => menu.step(down),
                None => self.findings.vertical(lines),
            }
        } else if self.on_coverage() {
            match self.coverage.menu {
                Some(_) => self.coverage.menu_step(down),
                None => self.coverage.vertical(lines),
            }
        } else if self.on_fix() {
            self.fix_vertical(lines);
        } else if self.form.choosing() {
            self.form.suggest.step(down);
        } else {
            self.scroll_form(lines);
        }
    }

    pub fn click(&mut self, hit: Hit) -> Act {
        self.hint = None;
        match hit {
            Hit::Tab(tab) => self.show_tab(tab),
            _ if self.starting() => {}
            Hit::Field(field) => self.edit(|form| form.focus_on(field)),
            Hit::Kind(kind) => self.edit(|form| form.take_kind(kind)),
            Hit::Topic(topic) => self.edit(|form| form.take_topic(topic)),
            Hit::Trifles(trifles) => self.edit(|form| form.take_trifles(trifles)),
            Hit::Offered(row) => self.edit(|form| form.take_row(row)),
            Hit::Turn { back } => self.edit(|form| form.turn(back)),
            Hit::Choose { field, back } => self.edit(|form| form.choose(field, back)),
            Hit::Start => return self.confirm(),
            Hit::CreateFix => return self.click_fix(),
        }
        Act::None
    }
}
