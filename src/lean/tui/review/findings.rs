//! The findings tab: what is listed, how it is grouped and filtered, where the
//! cursor is and what is marked. It talks to no daemon and draws nothing.

mod detail;
mod filter;
mod index;
pub(super) mod keys;
mod mark;
mod marks;
mod menu;
mod rows;
mod titles;

pub use detail::{Detail, FindingText};
pub use filter::Filter;
pub(super) use index::listed_order;
pub use index::{Group, GroupKey, Grouping, Index, Line};
pub use marks::Marks;
pub(super) use menu::flip;
pub use menu::{Choice, Menu};
pub use rows::{Finding, Listing, Page};
pub use titles::{CheckMeta, title_of};

use super::reply::CheckInfo;
use crate::lean::code_review::Source;
use std::collections::{BTreeMap, BTreeSet};

/// What the cursor stays on while lines come and go.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Key {
    Group(GroupKey),
    Finding(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Findings {
    pub listing: Listing,
    /// What each check of the review is called.
    pub checks: BTreeMap<String, CheckMeta>,
    pub marks: Marks,
    pub grouping: Grouping,
    pub filter: Filter,
    folded: BTreeSet<GroupKey>,
    pub index: Index,
    cursor: Option<Key>,
    /// The line of the cursor.
    pub at: usize,
    /// The first drawn line, and how many the last frame had room for.
    pub top: usize,
    pub height: usize,
    /// The last frame had room for the detail beside the list.
    pub wide: bool,
    pub menu: Option<Menu>,
    /// The text filter takes what is typed.
    pub searching: bool,
    pub detail: Detail,
    /// The finding to go to once it is listed.
    wanted: Option<String>,
}

impl Findings {
    /// The finding under the cursor.
    pub fn current(&self) -> Option<&Finding> {
        match self.index.lines.get(self.at)? {
            Line::Finding(row) => self.listing.rows.get(*row),
            Line::Group(_) => None,
        }
    }

    pub fn current_group(&self) -> Option<&Group> {
        match self.index.lines.get(self.at)? {
            Line::Group(group) => self.index.groups.get(*group),
            Line::Finding(_) => None,
        }
    }

    /// Whether the keys scroll the detail instead of moving in the list.
    pub fn reading(&self) -> bool {
        if self.wide {
            self.detail.focus
        } else {
            self.detail.open && self.current().is_some()
        }
    }

    /// Whether the detail is shown in place of the list.
    pub fn covers_list(&self) -> bool {
        !self.wide && self.reading()
    }

    /// The finding whose texts have to be read now.
    pub fn follow(&mut self) -> Option<String> {
        if !self.wide && !self.detail.open {
            return None;
        }
        let Some(Line::Finding(row)) = self.index.lines.get(self.at) else {
            return None;
        };
        self.detail.follow(&self.listing.rows[*row])
    }

    pub fn set_checks(&mut self, checks: &[CheckInfo]) {
        let named = checks.iter();
        let named = named.map(|check| (check.check.clone(), titles::check_meta(check)));
        let named: BTreeMap<_, _> = named.collect();
        if named != self.checks {
            self.checks = named;
            self.rebuild();
        }
    }

    pub fn merge(&mut self, page: Page) {
        if self.listing.merge(page) {
            self.rebuild();
        }
    }

    /// Shows the findings of one check and nothing else.
    pub fn show_only_check(&mut self, check: &str) {
        self.filter = Filter {
            checks: BTreeSet::from([check.to_owned()]),
            ..Filter::default()
        };
        // A folded group would hide what was asked for.
        self.folded.clear();
        self.menu = None;
        self.searching = false;
        self.detail.close();
        self.rebuild();
    }

    /// Goes to a finding and opens its detail, now or once it is listed.
    pub fn show(&mut self, id: String) {
        // A filter or a folded group would hide what was asked for.
        self.filter = Filter::default();
        self.folded.clear();
        self.menu = None;
        self.searching = false;
        self.wanted = Some(id);
        self.rebuild();
    }

    /// Whether the finding with this id is shown as soon as it is listed.
    #[cfg(test)]
    pub fn waits_for(&self, id: &str) -> bool {
        self.wanted.as_deref() == Some(id)
    }

    fn go_to_wanted(&mut self) {
        let listed = |id: &mut String| self.listing.position(id).is_some();
        let Some(id) = self.wanted.take_if(listed) else {
            return;
        };
        if let Some(at) = self.line_of(&Key::Finding(id)) {
            self.place(at);
            self.detail.open = true;
            self.detail.focus = self.wide;
        }
    }

    /// Builds the index again and keeps the cursor on what it was on, at the
    /// same height of the screen.
    pub fn rebuild(&mut self) {
        // Before the first cursor there is no height to keep.
        let held = self.cursor.is_some();
        let offset = held.then(|| self.at.saturating_sub(self.top));
        let view = index::View {
            rows: &self.listing.rows,
            marks: &self.marks,
            filter: &self.filter,
            checks: &self.checks,
        };
        self.index = Index::build(view, self.grouping, &self.folded);
        self.locate();
        self.top = offset.map_or(0, |offset| self.at.saturating_sub(offset));
        self.go_to_wanted();
    }

    fn locate(&mut self) {
        match self.cursor.as_ref().and_then(|key| self.line_of(key)) {
            Some(at) => self.place(at),
            None if self.cursor.is_none() => {
                let finding = |line: &Line| matches!(line, Line::Finding(_));
                let first = self.index.lines.iter().position(finding);
                self.place(first.unwrap_or_default());
            }
            // What the cursor was on is gone, and so is what was read of it.
            None => {
                self.detail.close();
                self.place(self.at);
            }
        }
    }

    /// What the line `at` is about.
    pub(super) fn key_at(&self, at: usize) -> Option<Key> {
        Some(match self.index.lines.get(at)? {
            Line::Group(group) => Key::Group(self.index.groups[*group].key.clone()),
            Line::Finding(row) => Key::Finding(self.listing.rows[*row].id.clone()),
        })
    }

    /// The line of `key`; of its group when the group is folded.
    fn line_of(&self, key: &Key) -> Option<usize> {
        let lines = &self.index.lines;
        match key {
            Key::Group(group) => {
                let groups = &self.index.groups;
                let found =
                    |line: &Line| matches!(line, Line::Group(at) if groups[*at].key == *group);
                lines.iter().position(found)
            }
            Key::Finding(id) => {
                let row = self.listing.position(id)?;
                let line = lines.iter().position(|line| *line == Line::Finding(row));
                let folded = || self.index.group_of(row).map(Line::Group);
                line.or_else(|| folded().and_then(|g| lines.iter().position(|line| *line == g)))
            }
        }
    }

    /// Puts the cursor on a line, or on the nearest one. An empty list keeps
    /// what the cursor was on.
    fn place(&mut self, at: usize) {
        self.at = at.min(self.index.lines.len().saturating_sub(1));
        let Some(key) = self.key_at(self.at) else {
            return;
        };
        if matches!(key, Key::Group(_)) {
            self.detail.close();
        }
        if self.cursor.as_ref() != Some(&key) {
            self.cursor = Some(key);
            self.detail.moved();
        }
    }

    pub fn move_by(&mut self, lines: isize) {
        self.place(self.at.saturating_add_signed(lines));
    }

    /// Moves to the next or the previous finding, past the group lines.
    pub fn step(&mut self, down: bool) {
        let finding = |at: &usize| matches!(self.index.lines[*at], Line::Finding(_));
        let found = if down {
            (self.at + 1..self.index.lines.len()).find(finding)
        } else {
            (0..self.at).rev().find(finding)
        };
        if let Some(at) = found {
            self.place(at);
        }
    }

    pub fn regroup(&mut self) {
        self.grouping = self.grouping.other();
        self.rebuild();
    }

    /// Folds or unfolds the group of the cursor, which goes to its line.
    pub fn fold(&mut self) {
        let group = match self.index.lines.get(self.at) {
            Some(Line::Group(group)) => Some(*group),
            Some(Line::Finding(row)) => self.index.group_of(*row),
            None => None,
        };
        let Some(key) = group.map(|group| self.index.groups[group].key.clone()) else {
            return;
        };
        if !self.folded.remove(&key) {
            self.folded.insert(key.clone());
        }
        self.cursor = Some(Key::Group(key));
        self.rebuild();
    }

    pub fn folded(&self, key: &GroupKey) -> bool {
        self.folded.contains(key)
    }

    pub fn open_menu(&mut self) {
        let rows = self.listing.rows.iter().filter(|row| !row.fixed());
        let reported = rows.flat_map(|row| row.also.iter().chain([&row.check]));
        let mut checks: BTreeSet<String> = reported.cloned().collect();
        checks.extend(self.filter.checks.iter().cloned());
        let sources = self.checks.values().filter_map(|check| check.source);
        let sources = sources.map(Source::name).collect();
        self.menu = Some(Menu::new(&sources, checks));
    }

    /// What Ctrl+Y copies when nothing is selected with the pointer.
    pub fn copy_text(&self) -> Option<String> {
        let found = self.current()?;
        let (number, severity) = (found.number, found.severity.name());
        let head = format!("F{number} {severity} {} {}", found.check, found.location());
        let text = self.detail.text.as_ref().filter(|text| text.id == found.id);
        Some(match text {
            Some(text) => format!(
                "{head}\n\nProblem\n{}\n\nEvidence\n{}\n\nSuggested fix\n{}",
                text.problem, text.evidence, text.suggestion
            ),
            None => head,
        })
    }
}
