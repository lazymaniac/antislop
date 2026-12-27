//! What the review screen holds and how daemon replies change it. It talks to
//! no daemon and draws nothing.

mod coverage;
pub mod daemon;
mod findings;
mod fix;
mod keys;
mod reply;
mod scope;
#[cfg(test)]
mod tests;

use crate::lean::code_review::{CHECK_SCOPE_AGAIN, Scope};
pub use coverage::{Asked, Coverage, Item, STATES, Skipped};
pub use coverage::{Group as CoverageGroup, GroupKey as CoverageKey, Line as CoverageLine};
pub use findings::{
    CheckMeta, Choice, Detail, Finding, FindingText, Findings, Group, GroupKey, Grouping, Line,
    Page,
};
pub use fix::{Confirm, Counts, FixButton, FixLine, FixTab, Totals};
pub use keys::Act;
pub use reply::{
    Advice, CheckInfo, Failure, FileCheck, FileRow, FixCheck, FixReply, FixShown, Fresh, PartInfo,
    Preview, Read, Reply, ReviewInfo, SkippedFile, Started,
};
pub use scope::{Field, Kind, ScopeForm};

use ratatui::layout::{Position, Rect};
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Findings,
    Coverage,
    Fix,
}

impl Tab {
    pub const ALL: [Self; 3] = [Self::Findings, Self::Coverage, Self::Fix];

    pub fn label(self) -> &'static str {
        match self {
            Self::Findings => "1 Findings",
            Self::Coverage => "2 Coverage",
            Self::Fix => "3 Fix",
        }
    }
}

const CHECK_HERE: &str = "This new session checks the scope itself; press Enter again to start.";

/// A scope that an agent prepared for the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Requested {
    /// The event that asked for it, which tells one request from the next.
    pub seq: u64,
    pub scope: Scope,
}

/// What the session holds, as far as the daemon has said.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Held {
    #[default]
    Unread,
    Nothing,
    Review(Box<ReviewInfo>),
    /// Why it cannot be read.
    Unavailable(String),
    /// A review started and no read has succeeded since.
    StartedUnread(String),
}

/// How far the scope on the form is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ScopeCheck {
    #[default]
    Unchecked,
    /// The request that resolves it.
    Checking(u64),
    Checked(Box<Preview>),
    Starting(Box<Preview>),
    /// Why the daemon did not check or start it.
    Refused(Failure),
}

/// What a click on the drawn screen means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Field(Option<Field>),
    /// The arrow before or after the kind.
    Turn {
        back: bool,
    },
    Start,
    Tab(Tab),
    /// The button of the Fix tab.
    CreateFix,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReviewScreen {
    pub visible: bool,
    pub form: ScopeForm,
    pub tab: Tab,
    pub held: Held,
    pub check: ScopeCheck,
    /// `n` asked for another review beside the one held.
    pub renewing: bool,
    /// The first content row on screen.
    pub scroll: usize,
    /// Set by typing, so that the next frame shows the focused row.
    pub follow_focus: bool,
    /// Why the last key did nothing.
    pub hint: Option<String>,
    /// Where the last frame drew what a click can reach.
    pub hits: Vec<(Rect, Hit)>,
    pub findings: Findings,
    pub coverage: Coverage,
    pub fix: FixTab,
    /// A stop or a continue is not answered yet.
    pub controlling: bool,
    /// Another frontend controls the session.
    pub observer: bool,
    last_enter: Option<Instant>,
    checks: u64,
    reads: u64,
    /// The newest read answered; older replies are dropped.
    answered: u64,
    /// The newest prepared request the form was filled with.
    prepared: u64,
    /// Set while a prepared scope waits for the first read, which says what the
    /// screen holds; the value is whether the session is paused.
    unshown: Option<bool>,
}

impl ReviewScreen {
    /// Whether a session has its screen up.
    pub fn on_display(screen: Option<&Self>) -> bool {
        screen.is_some_and(|screen| screen.visible)
    }

    pub fn on_scope_step(&self) -> bool {
        self.renewing || !matches!(self.held, Held::Review(_))
    }

    pub fn on_findings(&self) -> bool {
        !self.on_scope_step() && self.tab == Tab::Findings
    }

    pub fn on_coverage(&self) -> bool {
        !self.on_scope_step() && self.tab == Tab::Coverage
    }

    /// Whether a text field of the screen takes what is typed.
    pub fn typing(&self) -> bool {
        let field = self.on_scope_step() && self.form.focus.is_some();
        field
            || (self.on_findings() && self.findings.searching)
            || (self.on_coverage() && self.coverage.searching)
    }

    /// The marked findings of the session's review; `None` while unknown. The
    /// listed rows also know what was marked on this screen since the review
    /// was read.
    pub fn marked(&self) -> Option<u64> {
        match &self.held {
            Held::Nothing => Some(0),
            Held::Review(_) if self.findings.listing.loaded => Some(self.findings.index.marked),
            Held::Review(review) => Some(review.marked),
            Held::Unread | Held::Unavailable(_) | Held::StartedUnread(_) => None,
        }
    }

    /// The number of the next read.
    pub fn next_read(&mut self) -> u64 {
        self.reads += 1;
        self.reads
    }

    /// Takes in a reply and returns what has to be asked next.
    pub fn apply(&mut self, reply: Reply) -> Act {
        match reply {
            Reply::Read { request, result } if request > self.answered => {
                self.answered = request;
                let found = matches!(result, Ok(Some(_)));
                self.read(result);
                if found {
                    return self.load_findings();
                }
            }
            Reply::Findings(result) => return self.listed(result),
            Reply::Finding { id, result } => self.opened(id, result),
            Reply::Fix(reply) => return self.fix_replied(reply),
            Reply::Skipped(result) => self.skipped(result),
            Reply::Files(result) => self.files_listed(result),
            Reply::FileChecks { path, result } => self.file_checked(path, result),
            Reply::Controlled(result) => return self.controlled(result),
            Reply::Marked { request, result } => {
                self.findings.mark_answered(request, result.is_ok());
                self.hint = result.err().or(self.hint.take());
            }
            Reply::Checked { request, result } if self.check == ScopeCheck::Checking(request) => {
                self.checked(result);
            }
            Reply::Started(Err(failure)) => return self.start_refused(failure),
            // The app handles a start that ran, which may be in another session.
            Reply::Read { .. } | Reply::Checked { .. } | Reply::Started(Ok(_)) => {}
        }
        Act::None
    }

    /// Asks for the findings that changed, unless a request for them is out.
    fn load_findings(&mut self) -> Act {
        let after = self.findings.listing.ask();
        after.map_or(Act::None, |after| Act::Load { after })
    }

    fn listed(&mut self, result: Result<Page, String>) -> Act {
        let again = self.findings.listing.answered();
        let more = match result {
            Ok(page) => {
                let more = page.more;
                self.findings.merge(page);
                self.release_started_fix();
                more
            }
            Err(reason) => {
                self.findings.listing.failed = Some(reason);
                false
            }
        };
        self.rebuild_coverage();
        if again || more {
            self.load_findings()
        } else {
            Act::None
        }
    }

    /// What the screen asks on its own: the check of a prepared scope once a
    /// read was answered, else what the shown tab still has to read: the texts
    /// of its finding, the files of the coverage or the preview of a fix.
    pub fn follow(&mut self) -> Act {
        if self.held != Held::Unread
            && let Some(paused) = self.unshown.take()
        {
            return self.bring_up_form(paused);
        }
        if let Held::Review(review) = &self.held
            && self.on_coverage()
        {
            return self.coverage.next_read(review.revision);
        }
        if self.on_fix() {
            return self.fix_next_request();
        }
        if !self.on_findings() {
            return Act::None;
        }
        let id = self.findings.follow();
        id.map_or(Act::None, |id| Act::Open { id })
    }

    /// A failed read keeps the review already shown.
    fn read(&mut self, result: Read) {
        match result {
            Ok(Some(review)) => {
                self.findings.set_checks(&review.results);
                self.held = Held::Review(Box::new(review));
                self.rebuild_coverage();
            }
            Ok(None) => {
                self.held = Held::Nothing;
                self.renewing = false;
            }
            Err(reason) if matches!(self.held, Held::Review(_)) => self.hint = Some(reason),
            // It says more than the failure of a later read.
            Err(_) if matches!(self.held, Held::StartedUnread(_)) => {}
            Err(reason) => self.held = Held::Unavailable(reason),
        }
    }

    fn checked(&mut self, result: Result<Preview, String>) {
        self.check = match result {
            Ok(preview) => ScopeCheck::Checked(Box::new(preview)),
            Err(reason) => ScopeCheck::Refused(Failure::refused(reason)),
        };
        self.scroll = 0;
        self.follow_focus = false;
    }

    fn start_refused(&mut self, failure: Failure) -> Act {
        if failure.reason == CHECK_SCOPE_AGAIN {
            return self.begin_check();
        }
        let uncertain = failure.uncertain;
        self.check = ScopeCheck::Refused(failure);
        self.scroll = 0;
        self.follow_focus = false;
        if uncertain { Act::Read } else { Act::None }
    }

    /// The new review replaces whatever the screen showed. One that cannot be
    /// read back leaves the reason instead.
    pub fn started(&mut self, review: Read) {
        self.held = Held::Unread;
        self.coverage = Coverage::default();
        self.fix = FixTab::default();
        match review {
            Err(reason) => {
                let unread = format!("The review started but cannot be read: {reason}");
                self.held = Held::StartedUnread(unread);
            }
            read => self.read(read),
        }
        self.answered = self.reads;
        self.unshown = None;
        self.check = ScopeCheck::Unchecked;
        self.renewing = false;
        self.tab = Tab::Findings;
        self.scroll = 0;
    }

    /// Hides the screen of a session whose review starts in another one and
    /// returns the screen for that one: the same scope, and when Enter was last
    /// pressed, so that a held one still does not start.
    pub fn leave_behind(&mut self) -> ReviewScreen {
        self.visible = false;
        self.check = ScopeCheck::Unchecked;
        ReviewScreen {
            form: self.form.clone(),
            last_enter: self.last_enter,
            ..Default::default()
        }
    }

    /// Takes over a start that may not run in this session, made for it.
    pub fn take_over(&mut self, failure: Failure, review: Read) -> Act {
        self.read(review);
        let uncertain = failure.uncertain;
        let act = self.start_refused(failure);
        if !uncertain {
            self.hint = Some(CHECK_HERE.into());
        }
        act
    }

    /// Forgets a request that cannot be sent from here.
    pub fn abandon(&mut self, act: &Act) {
        match act {
            Act::Check { .. } => self.check = ScopeCheck::Unchecked,
            Act::Load { .. } => {
                self.findings.listing.answered();
            }
            Act::Open { .. } => {
                self.findings.detail.abandon();
                self.fix.detail.abandon();
            }
            Act::PreviewFix { .. } => self.fix.preview.forget(),
            Act::Fix { .. } => self.fix.confirm = Confirm::Idle,
            Act::Skipped => self.coverage.skipped = Skipped::Unread,
            Act::Files(_) | Act::FileChecks { .. } => self.coverage.files.abandon(),
            Act::Stop | Act::Continue => self.controlling = false,
            Act::None | Act::Read | Act::Start { .. } | Act::Mark { .. } | Act::OpenFix(_) => {}
        }
    }

    /// What a key or a click opens at a point of the last frame.
    pub fn hit(&self, column: u16, row: u16) -> Option<Hit> {
        let at = Position::new(column, row);
        let found = self.hits.iter().find(|(area, _)| area.contains(at));
        found.map(|(_, hit)| *hit)
    }
}
