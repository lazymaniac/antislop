//! The Fix tab as lines: the marked findings and what would become of them,
//! then the findings that were sent to a fix.

use super::{Confirm, Cursor, ReviewScreen};
use crate::lean::code_review::Outcome;
use crate::lean::tui::review::findings::listed_order;
use crate::lean::tui::review::{Advice, FixCheck, FixShown, Fresh};
use std::collections::HashMap;

/// The groups of the new selection, in their order.
const GROUPS: [Fresh; 3] = [Fresh::NotOnMain, Fresh::Outdated, Fresh::Ready];

/// How many findings are marked, and in which groups once that is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub marked: u64,
    /// In the order of [`GROUPS`].
    pub groups: Option<[u64; 3]>,
}

/// The findings that were sent to a fix, by how far they came.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub fixed: u64,
    pub failing: u64,
    pub left: u64,
    pub running: u64,
}

impl Totals {
    fn add(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Fixed => self.fixed += 1,
            Outcome::Failing => self.failing += 1,
            Outcome::Left => self.left += 1,
            Outcome::Waiting | Outcome::Fixing | Outcome::Checking => self.running += 1,
        }
    }
}

/// A line of the tab; findings are rows of the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixLine {
    /// The findings are not all read.
    Reading,
    NothingMarked,
    Summary(Counts),
    Agents,
    Heading(Fresh, u64),
    Marked(usize),
    /// Why the daemon did not start the confirmed fix.
    Refused,
    /// The button, or why there is none.
    Button,
    Blank,
    Totals(Totals),
    Started(usize),
}

/// What stands where the button is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FixButton<'a> {
    /// The preview of the marks is not here yet.
    Checking,
    Offer(&'a FixShown),
    Sending,
    Started,
    /// An earlier fix in the session is not finished.
    Running,
    /// No marked finding is on this branch, where the fix would start.
    NoneOn(&'a str),
    /// Why no fix can start in the repository.
    Blocked(&'a str),
    /// Why the preview could not be read.
    Failed(&'a str),
}

impl ReviewScreen {
    fn shown_preview(&self) -> Option<&FixShown> {
        match &self.fix.preview.answer {
            Some(Ok(FixCheck::Shown(shown))) => Some(shown),
            _ => None,
        }
    }

    /// The branch the fix would start from, once a preview named it.
    pub fn fix_start(&self) -> Option<&str> {
        Some(&self.shown_preview()?.start)
    }

    pub fn advice(&self) -> Option<&Advice> {
        self.shown_preview()?.recommendation.as_ref()
    }

    pub fn fix_button(&self) -> FixButton<'_> {
        let marked = self.marked_ids();
        match &self.fix.confirm {
            Confirm::Sending(_) => return FixButton::Sending,
            Confirm::Started(sent) if *sent == marked => return FixButton::Started,
            _ if self.fix_running() => return FixButton::Running,
            _ => {}
        }
        match self.fix.preview.current(&marked) {
            None => FixButton::Checking,
            Some(Err(reason)) => FixButton::Failed(reason),
            Some(Ok(FixCheck::Blocked { blocked })) => FixButton::Blocked(blocked),
            Some(Ok(FixCheck::Shown(shown))) if shown.fixes == 0 => FixButton::NoneOn(&shown.start),
            Some(Ok(FixCheck::Shown(shown))) => FixButton::Offer(shown),
        }
    }

    pub fn fix_lines(&self) -> Vec<FixLine> {
        if !self.findings.listing.loaded {
            return vec![FixLine::Reading];
        }
        let mut lines = self.selection_lines();
        lines.extend(self.started_lines());
        lines
    }

    /// The marked findings by group, then the button.
    fn selection_lines(&self) -> Vec<FixLine> {
        let marked = self.marked_rows();
        let refused = matches!(self.fix.confirm, Confirm::Refused(_));
        let refused = refused.then_some(FixLine::Refused);
        if marked.is_empty() {
            // A lost reply may have started the fix that cleared the marks.
            let nothing = [FixLine::NothingMarked].into_iter();
            return nothing.chain(refused).collect();
        }
        let groups = self.groups_of(&marked);
        let known = self.shown_preview().is_some();
        let current = !matches!(self.fix_button(), FixButton::Checking);
        let counted = GROUPS.map(|group| count(&groups, Some(group)));
        let mut lines = vec![FixLine::Summary(Counts {
            marked: marked.len() as u64,
            groups: (known && current).then_some(counted),
        })];
        lines.extend(self.fix_agents().map(|_| FixLine::Agents));
        lines.extend(grouped(&marked, &groups));
        lines.extend(refused);
        lines.push(FixLine::Button);
        lines
    }

    /// The marked rows in the order findings are listed.
    fn marked_rows(&self) -> Vec<usize> {
        let rows = &self.findings.listing.rows;
        let marks = &self.findings.marks;
        let mut marked: Vec<usize> = (0..rows.len())
            .filter(|&row| marks.shown(&rows[row]))
            .collect();
        marked.sort_by(|&a, &b| listed_order(&rows[a]).cmp(&listed_order(&rows[b])));
        marked
    }

    /// Where the newest preview put each finding; `None` for one it did not
    /// see.
    fn groups_of(&self, marked: &[usize]) -> Vec<Option<Fresh>> {
        let previewed = self.shown_preview().into_iter();
        let previewed = previewed.flat_map(|shown| &shown.findings);
        let found: HashMap<&str, Fresh> = previewed
            .map(|found| (found.id.as_str(), found.freshness))
            .collect();
        let rows = &self.findings.listing.rows;
        let ids = marked.iter().map(|&row| rows[row].id.as_str());
        ids.map(|id| found.get(id).copied()).collect()
    }

    /// The findings that were sent to a fix and are not marked again, the ones
    /// that need a look first.
    fn started_lines(&self) -> Vec<FixLine> {
        let rows = &self.findings.listing.rows;
        let mut totals = Totals::default();
        let outcomes = rows.iter().filter_map(|row| row.outcome);
        outcomes.for_each(|outcome| totals.add(outcome));
        if totals == Totals::default() {
            return Vec::new();
        }
        let listed =
            |&row: &usize| rows[row].outcome.is_some() && !self.findings.marks.shown(&rows[row]);
        let mut started: Vec<usize> = (0..rows.len()).filter(listed).collect();
        started.sort_by_key(|&row| (rank(rows[row].outcome), listed_order(&rows[row])));
        let head = [FixLine::Blank, FixLine::Totals(totals)];
        head.into_iter()
            .chain(started.into_iter().map(FixLine::Started))
            .collect()
    }

    /// Whether the cursor can stand on the line.
    pub fn is_stop(&self, line: FixLine) -> bool {
        match line {
            FixLine::Marked(_) | FixLine::Started(_) => true,
            FixLine::Button => {
                matches!(self.fix_button(), FixButton::Offer(_) | FixButton::Sending)
            }
            _ => false,
        }
    }

    /// The line of the cursor: what it was on, else the nearest it can stand
    /// on. It waits for a button that is still being checked.
    pub fn fix_cursor(&self, lines: &[FixLine]) -> Option<usize> {
        let on = |&at: &usize| self.is_on(lines[at]) && self.is_stop(lines[at]);
        if let Some(at) = (0..lines.len()).find(on) {
            return Some(at);
        }
        let awaited = self.fix.cursor == Cursor::Button
            && lines.contains(&FixLine::Button)
            && self.fix_button() == FixButton::Checking;
        if awaited {
            return None;
        }
        let stops = (0..lines.len()).filter(|&at| self.is_stop(lines[at]));
        stops.min_by_key(|at| (at.abs_diff(self.fix.at), *at < self.fix.at))
    }

    fn is_on(&self, line: FixLine) -> bool {
        match (&self.fix.cursor, line) {
            (Cursor::Button, FixLine::Button) => true,
            (Cursor::Finding(id), FixLine::Marked(row) | FixLine::Started(row)) => {
                self.findings.listing.rows[row].id == *id
            }
            _ => false,
        }
    }

    /// Keeps where the cursor's line was drawn, to stay near it when its
    /// finding leaves.
    pub fn remember_fix_line(&mut self, at: usize) {
        self.fix.at = at;
    }

    /// What the cursor stays on when it is put on `line`.
    pub(in crate::lean::tui::review) fn cursor_on(&self, line: FixLine) -> Cursor {
        match line {
            FixLine::Marked(row) | FixLine::Started(row) => {
                Cursor::Finding(self.findings.listing.rows[row].id.clone())
            }
            _ => Cursor::Button,
        }
    }

    /// Puts the cursor on a line it can stand on.
    pub fn place_fix(&mut self, lines: &[FixLine], at: usize) {
        let cursor = self.cursor_on(lines[at]);
        self.fix.at = at;
        self.fix.free = false;
        if self.fix.cursor != cursor {
            self.fix.cursor = cursor;
            self.fix.detail.moved();
        }
    }
}

fn count(groups: &[Option<Fresh>], wanted: Option<Fresh>) -> u64 {
    groups.iter().filter(|group| **group == wanted).count() as u64
}

/// The rows under their groups; those no preview saw come first, without one.
fn grouped(rows: &[usize], groups: &[Option<Fresh>]) -> Vec<FixLine> {
    let mut lines = Vec::new();
    for wanted in [None].into_iter().chain(GROUPS.map(Some)) {
        let members = rows.iter().zip(groups);
        let members = members.filter(|(_, group)| **group == wanted);
        let found = count(groups, wanted);
        lines.extend(
            wanted
                .filter(|_| found > 0)
                .map(|group| FixLine::Heading(group, found)),
        );
        lines.extend(members.map(|(&row, _)| FixLine::Marked(row)));
    }
    lines
}

fn rank(outcome: Option<Outcome>) -> u8 {
    match outcome {
        Some(Outcome::Failing) => 0,
        Some(Outcome::Left) => 1,
        Some(Outcome::Checking) => 2,
        Some(Outcome::Fixing) => 3,
        Some(Outcome::Waiting) => 4,
        Some(Outcome::Fixed) | None => 5,
    }
}
