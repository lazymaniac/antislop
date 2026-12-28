//! The findings as the daemon listed them, and how far they are read.

use crate::lean::code_review::{FindingState, Origin, Outcome, Severity, markable, place_text};
use crate::lean::store::FixRef;
use crate::lean::tui::sanitize::{sanitize, sanitize_line};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::mem;

/// A finding without its long texts.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Finding {
    pub id: String,
    pub number: u32,
    pub check: String,
    pub origin: Origin,
    pub severity: Severity,
    pub state: FindingState,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// As the daemon last said; [`super::Marks`] says what the screen shows.
    pub marked: bool,
    pub outcome: Option<Outcome>,
    /// What became of the fix; cut to a short length by the daemon.
    #[serde(default)]
    pub outcome_note: String,
    /// The newest fix that took the finding.
    #[serde(default)]
    pub fix: Option<FixRef>,
    /// Its recheck gave no answer and may be repeated.
    #[serde(default)]
    pub unchecked: bool,
    /// Other checks that reported the same defect.
    #[serde(default)]
    pub also: Vec<String>,
    pub revision: u64,
}

impl Finding {
    pub fn markable(&self) -> bool {
        markable(self.state, self.outcome)
    }

    pub fn in_fix(&self) -> bool {
        use Outcome::{Checking, Fixing, Waiting};
        matches!(self.outcome, Some(Waiting | Fixing | Checking))
    }

    pub fn fixed(&self) -> bool {
        self.outcome == Some(Outcome::Fixed)
    }

    /// Whether `check` reported it, alone or with others.
    pub fn found_by(&self, check: &str) -> bool {
        self.check == check || self.also.iter().any(|other| other == check)
    }

    /// `path:line`, as far as the finding names one.
    pub fn location(&self) -> String {
        match &self.path {
            Some(path) => place_text(path, self.line),
            None => "no file".into(),
        }
    }

    /// How far a fix of it came; nothing when it was never sent to one.
    pub fn outcome_word(&self) -> Option<&'static str> {
        match self.outcome? {
            Outcome::Waiting | Outcome::Fixing | Outcome::Checking => Some("in fix"),
            Outcome::Failing => Some("failing"),
            Outcome::Left => Some("left"),
            Outcome::Fixed => None,
        }
    }

    /// Takes control sequences out of what is drawn.
    pub(in crate::lean::tui) fn cleaned(mut self) -> Self {
        self.check = sanitize_line(&self.check);
        self.path = self.path.map(|path| sanitize(&path).replace('\n', " "));
        self.outcome_note = sanitize_line(&self.outcome_note);
        for check in &mut self.also {
            *check = sanitize_line(check);
        }
        self
    }
}

/// One reply of `review_findings`.
#[derive(Debug, Clone, Deserialize)]
pub struct Page {
    pub findings: Vec<Finding>,
    pub more: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listing {
    pub rows: Vec<Finding>,
    ids: HashMap<String, usize>,
    /// The revision and number of the last listed row.
    after: (u64, u32),
    /// A request is out.
    loading: bool,
    /// Asked for again while it was out.
    again: bool,
    /// Every page was read at least once.
    pub loaded: bool,
    /// Why the last request was not answered with findings.
    pub failed: Option<String>,
}

impl Listing {
    /// Where to read from now; `None` while a request is out, which is then
    /// followed by another.
    pub fn ask(&mut self) -> Option<(u64, u32)> {
        self.again = self.loading;
        let free = !mem::replace(&mut self.loading, true);
        if free {
            self.failed = None;
        }
        free.then_some(self.after)
    }

    /// Ends the request that is out; true when another has to follow.
    pub fn answered(&mut self) -> bool {
        self.loading = false;
        mem::take(&mut self.again)
    }

    /// Takes in a page, whose rows are in the order of revision and number.
    /// A row that is known changes only for a later revision. True when a row
    /// was added or changed.
    pub fn merge(&mut self, page: Page) -> bool {
        self.loaded |= !page.more;
        let mut changed = false;
        for row in page.findings {
            self.after = self.after.max((row.revision, row.number));
            changed |= self.take_in(row.cleaned());
        }
        changed
    }

    fn take_in(&mut self, row: Finding) -> bool {
        match self.ids.get(&row.id) {
            Some(&at) if row.revision > self.rows[at].revision => self.rows[at] = row,
            Some(_) => return false,
            None => {
                self.ids.insert(row.id.clone(), self.rows.len());
                self.rows.push(row);
            }
        }
        true
    }

    pub fn set_marked(&mut self, ids: &BTreeSet<String>, marked: bool) {
        for &at in ids.iter().filter_map(|id| self.ids.get(id)) {
            self.rows[at].marked = marked;
        }
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.ids.get(id).copied()
    }
}
