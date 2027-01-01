//! The Fix tab: what a fix of the marked findings would take, and how far the
//! fixes that were started are. It talks to no daemon and draws nothing.

mod bulk;
mod button;
mod keys;
mod lines;
mod replies;
mod rounds;

pub use bulk::Bulk;
pub use button::FixButton;
pub use lines::{Counts, FixLine, Totals};

use super::findings::{Detail, Finding};
use super::{Act, FixCheck, ReviewScreen, Tab};
use crate::lean::tasks::AgentSet;
use std::collections::BTreeSet;
use std::mem;

/// The marked findings, by id.
type Marked = BTreeSet<String>;

/// The preview of the marked findings, asked for again whenever they change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreviewState {
    /// The marks of the newest request.
    asked: Option<Marked>,
    requests: u64,
    pending: bool,
    /// The newest answer, which may be of earlier marks.
    pub answer: Option<Result<FixCheck, String>>,
}

impl PreviewState {
    /// The number of the request for `marked`, unless that was asked.
    fn ask(&mut self, marked: Marked) -> Option<u64> {
        if self.asked.as_ref() == Some(&marked) {
            return None;
        }
        self.asked = Some(marked);
        self.pending = true;
        self.requests += 1;
        Some(self.requests)
    }

    fn answered(&mut self, request: u64, result: Result<FixCheck, String>) {
        if request == self.requests {
            self.pending = false;
            self.answer = Some(result);
        }
    }

    /// The answer for these marks, once it is here.
    fn current(&self, marked: &Marked) -> Option<&Result<FixCheck, String>> {
        let fresh = !self.pending && self.asked.as_ref() == Some(marked);
        self.answer.as_ref().filter(|_| fresh)
    }

    /// Has the next look ask again.
    pub fn forget(&mut self) {
        self.asked = None;
        self.pending = false;
    }
}

/// Where the last confirmation is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Confirm {
    #[default]
    Idle,
    /// The fix of these marks is asked for.
    Sending(Marked),
    /// It started; the marks stay until the findings are read again.
    Started(Marked),
    /// Why the daemon did not start it.
    Refused(String),
}

/// What the cursor stays on while lines come and go.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Button,
    Bulk(Bulk),
    Finding(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FixTab {
    pub preview: PreviewState,
    /// The agents the user chose; the recommended ones until then.
    agents: Option<AgentSet>,
    /// Whether the plans of the next rounds start without the user.
    accept_plans: bool,
    pub confirm: Confirm,
    cursor: Cursor,
    /// The line of the cursor.
    at: usize,
    /// The first drawn row, and how many the last frame had room for.
    pub top: usize,
    pub height: usize,
    /// Scrolled past the first or last row, away from the cursor.
    pub free: bool,
    /// The finding opened with Enter.
    pub detail: Detail,
    /// Fix sessions that wait for the user.
    pub waiting: BTreeSet<String>,
    /// The session of the review, which its next fix runs in too.
    pub session: String,
    /// A fix ran there at the last look.
    running: bool,
}

impl ReviewScreen {
    pub fn on_fix(&self) -> bool {
        !self.on_scope_step() && self.tab == Tab::Fix
    }

    /// The marks as the screen shows them.
    fn marked_ids(&self) -> Marked {
        let rows = self.findings.listing.rows.iter();
        let marked = rows.filter(|row| self.findings.marks.shown(row));
        marked.map(|row| row.id.clone()).collect()
    }

    /// The agents a confirmation would be sent with.
    pub fn fix_agents(&self) -> Option<AgentSet> {
        let advised = || self.advice().map(|advice| advice.agents.clone());
        let running = self.fix_rounds().and_then(|rounds| rounds.agents.clone());
        running.or_else(|| self.fix.agents.clone()).or_else(advised)
    }

    /// Whether the user chose the agents of the next fix.
    pub fn chose_fix_agents(&self) -> bool {
        self.fix.agents.is_some()
    }

    /// Only for the next fix.
    pub fn choose_fix_agents(&mut self, agents: AgentSet) {
        self.fix.agents = Some(agents);
    }

    /// The finding under the cursor of the Fix tab. An opened one stays, also
    /// when Space takes it off the tab.
    pub fn finding_at_cursor(&self) -> Option<&Finding> {
        let rows = &self.findings.listing.rows;
        if let Cursor::Finding(id) = &self.fix.cursor
            && self.fix.detail.open
        {
            return rows.iter().find(|row| row.id == *id);
        }
        let lines = self.fix_lines();
        match lines[self.fix_cursor(&lines)?] {
            FixLine::Marked(row) | FixLine::Started(row) => rows.get(row),
            _ => None,
        }
    }

    /// Whether a fix in the session of the review is not finished. One at a
    /// time runs there.
    pub fn fix_running(&self) -> bool {
        let mut rows = self.findings.listing.rows.iter();
        rows.any(|row| {
            let fix = row.fix.as_ref();
            row.in_fix() && fix.is_some_and(|fix| fix.conversation == self.fix.session)
        })
    }

    /// Asks for the preview of changed marks, else for the texts of the
    /// opened finding. The next fix may start from what the last one left, so
    /// the end of a fix asks for the preview again.
    pub(super) fn fix_next_request(&mut self) -> Act {
        let running = self.fix_running();
        if mem::replace(&mut self.fix.running, running) && !running {
            self.fix.preview.forget();
        }
        let marked = self.marked_ids();
        let settled = self.findings.listing.loaded && self.findings.marks.all_answered();
        if marked.is_empty() {
            self.fix.preview.forget();
        } else if settled && let Some(request) = self.fix.preview.ask(marked) {
            return Act::PreviewFix { request };
        }
        self.follow_fix_detail()
    }

    fn follow_fix_detail(&mut self) -> Act {
        if !self.fix.detail.open {
            return Act::None;
        }
        let Some(finding) = self.finding_at_cursor().cloned() else {
            return Act::None;
        };
        let id = self.fix.detail.follow(&finding);
        id.map_or(Act::None, |id| Act::Open { id })
    }

    /// The tab is asked for again, so the repository is looked at again.
    pub(in crate::lean::tui) fn reopen_fix(&mut self) {
        self.fix.preview.forget();
        self.fix.detail.close();
        self.fix.free = false;
        self.fix.forget_refusal();
    }
}

impl FixTab {
    /// Why a fix was refused is about the marks and the look it was said at.
    pub(super) fn forget_refusal(&mut self) {
        if matches!(self.confirm, Confirm::Refused(_)) {
            self.confirm = Confirm::Idle;
        }
    }
}
