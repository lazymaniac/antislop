//! The coverage tab: every check with its result, by source or by file, and the
//! files that were left out. It talks to no daemon and draws nothing.

mod files;
mod index;
mod keys;
mod replies;

pub use files::{Asked, Files};
pub use index::{Group, GroupKey, Index, Item, Line, View};

use super::findings::Grouping;
use super::keys::Act;
use super::reply::SkippedFile;
use crate::lean::code_review::{CheckStatus, admits, mentions};
use crate::lean::tui::InputBuffer;
use std::collections::BTreeSet;

/// The states in the order the screen names them.
pub const STATES: [CheckStatus; 5] = [
    CheckStatus::Failed,
    CheckStatus::Passed,
    CheckStatus::NotApplicable,
    CheckStatus::NotReached,
    CheckStatus::SwitchedOff,
];

/// The skipped and unreadable files, which are read once per review.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Skipped {
    #[default]
    Unread,
    Reading,
    Listed(Vec<SkippedFile>),
    Failed(String),
}

/// Which rows the list shows. No state chosen lets all pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub states: BTreeSet<CheckStatus>,
    pub text: InputBuffer,
}

impl Filter {
    fn admits(&self, status: CheckStatus) -> bool {
        admits(&self.states, &status)
    }

    fn matches(&self, fields: &[&str]) -> bool {
        mentions(fields, &self.text.text.to_lowercase())
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty() && self.text.is_empty()
    }
}

/// What the cursor stays on while lines come and go: a group, and the check or
/// the path of a row in it.
pub(super) type Key = (GroupKey, Option<String>);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coverage {
    pub grouping: Grouping,
    pub filter: Filter,
    pub skipped: Skipped,
    /// The rows of the view by file.
    pub files: Files,
    pub index: Index,
    /// The groups whose fold the user turned.
    turned: BTreeSet<GroupKey>,
    cursor: Option<Key>,
    /// The line of the cursor.
    pub at: usize,
    /// The first drawn line, and how many the last frame had room for.
    pub top: usize,
    pub height: usize,
    /// The cursor of the state menu while it is open.
    pub menu: Option<usize>,
    /// The text filter takes what is typed.
    pub searching: bool,
    /// How far the row shown in full is scrolled; `None` while the list shows.
    pub open: Option<usize>,
}

impl Coverage {
    pub fn current(&self) -> Option<Line> {
        self.index.lines.get(self.at).copied()
    }

    /// Asks for the skipped files, unless that was done.
    fn ask_skipped(&mut self) -> Act {
        if self.skipped != Skipped::Unread {
            return Act::None;
        }
        self.skipped = Skipped::Reading;
        Act::Skipped
    }

    /// What the tab still has to read of a review at `revision`: the skipped
    /// files once, and while the view by file is up its files.
    pub fn next_read(&mut self, revision: u64) -> Act {
        let skipped = self.ask_skipped();
        if skipped != Act::None || self.grouping != Grouping::File {
            return skipped;
        }
        let wanted = Asked {
            revision,
            states: self.filter.states.iter().copied().collect(),
            text: self.filter.text.text.clone(),
        };
        let groups = self.index.groups.iter().filter(|group| !group.folded);
        let unfolded = groups.filter_map(|group| match &group.key {
            GroupKey::File(path) => Some(path.as_str()),
            _ => None,
        });
        self.files.ask(wanted, unfolded)
    }

    /// Builds the lines again and keeps the cursor on what it was on. A list
    /// scrolled down keeps it at the same height; one at its top stays there.
    pub fn rebuild(&mut self, view: View<'_>) {
        let offset = self.at.saturating_sub(self.top);
        self.index = Index::build(view, self);
        let at = match &self.cursor {
            Some(key) => self.index.line_of(key).unwrap_or(self.at),
            None => self.index.first_row(),
        };
        self.place(at);
        if self.top > 0 {
            self.top = self.at.saturating_sub(offset);
        }
    }

    /// What the line `at` is about.
    pub(super) fn key_at(&self, at: usize) -> Option<Key> {
        let line = self.index.lines.get(at)?;
        Some(self.index.key_of(*line))
    }

    /// Puts the cursor on a line, or on the nearest one.
    fn place(&mut self, at: usize) {
        self.at = at.min(self.index.lines.len().saturating_sub(1));
        let Some(key) = self.key_at(self.at) else {
            return;
        };
        if self.cursor.as_ref() != Some(&key) {
            self.cursor = Some(key);
            self.open = None;
        }
    }

    /// Scrolls the row shown in full or moves in the list.
    pub fn vertical(&mut self, lines: isize) {
        match self.open {
            Some(scroll) => self.open = Some(scroll.saturating_add_signed(lines)),
            None => self.place(self.at.saturating_add_signed(lines)),
        }
    }

    fn regroup(&mut self) {
        self.grouping = self.grouping.other();
    }

    /// Folds or unfolds the group of the cursor, which goes to its line.
    fn fold(&mut self) {
        let Some(line) = self.current() else {
            return;
        };
        let (group, _) = self.index.key_of(line);
        if !self.turned.remove(&group) {
            self.turned.insert(group.clone());
        }
        self.cursor = Some((group, None));
    }
}
