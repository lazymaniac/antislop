//! The list as groups and lines. It is built only when the rows, the marks, the
//! grouping, the filter or the folds change.

use super::{CheckMeta, Filter, Finding, Marks};
use crate::lean::code_review::{FindingState, Severity};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Grouping {
    #[default]
    Check,
    File,
}

impl Grouping {
    pub fn other(self) -> Self {
        match self {
            Self::Check => Self::File,
            Self::File => Self::Check,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupKey {
    Check(String),
    File(Option<String>),
    NotChecked,
    Notes,
    Outside,
}

impl GroupKey {
    fn of(finding: &Finding, grouping: Grouping) -> Self {
        match (finding.state, grouping) {
            (FindingState::NotChecked, _) => Self::NotChecked,
            (FindingState::Note, _) => Self::Notes,
            (FindingState::Outside, _) => Self::Outside,
            (_, Grouping::Check) => Self::Check(finding.check.clone()),
            (_, Grouping::File) => Self::File(finding.path.clone()),
        }
    }

    /// What nobody could test, notes and places outside the scope come last.
    fn rank(&self) -> u8 {
        match self {
            Self::Check(_) | Self::File(_) => 0,
            Self::NotChecked => 1,
            Self::Notes => 2,
            Self::Outside => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    /// Rows of the listing.
    pub members: Vec<usize>,
    /// The members that may be marked, and how many of those are.
    pub markable: usize,
    pub marked: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Group(usize),
    Finding(usize),
}

/// What the index is built from.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub rows: &'a [Finding],
    pub marks: &'a Marks,
    pub filter: &'a Filter,
    pub checks: &'a BTreeMap<String, CheckMeta>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    pub groups: Vec<Group>,
    pub lines: Vec<Line>,
    /// Every marked finding, and those of them the filter hides.
    pub marked: u64,
    pub hidden: u64,
}

/// The order in which findings are listed.
pub(in crate::lean::tui::review) fn listed_order(
    finding: &Finding,
) -> (Severity, Option<&str>, Option<u64>, u32) {
    let path = finding.path.as_deref();
    (finding.severity, path, finding.line, finding.number)
}

impl Index {
    pub fn build(view: View<'_>, grouping: Grouping, folded: &BTreeSet<GroupKey>) -> Self {
        let mut index = Self::default();
        let mut shown = index.sift(view);
        shown.sort_by(|&a, &b| listed_order(&view.rows[a]).cmp(&listed_order(&view.rows[b])));
        index.group(view, &shown, grouping);
        index.unfold(folded);
        index
    }

    /// The rows the filter lets through; counts the marks on the way.
    fn sift(&mut self, view: View<'_>) -> Vec<usize> {
        let mut shown = Vec::new();
        for (at, row) in view.rows.iter().enumerate() {
            if row.fixed() {
                continue;
            }
            let marked = view.marks.shown(row);
            let passes = view.filter.passes(row, view.checks.get(&row.check), marked);
            self.marked += u64::from(marked);
            self.hidden += u64::from(marked && !passes);
            shown.extend(passes.then_some(at));
        }
        shown
    }

    fn group(&mut self, view: View<'_>, shown: &[usize], grouping: Grouping) {
        let mut found = HashMap::new();
        for &at in shown {
            let row = &view.rows[at];
            let key = GroupKey::of(row, grouping);
            let group = *found.entry(key.clone()).or_insert_with(|| self.open(key));
            let group = &mut self.groups[group];
            group.members.push(at);
            group.markable += usize::from(row.markable());
            group.marked += usize::from(row.markable() && view.marks.shown(row));
        }
        self.groups.sort_by_key(|group| group.key.rank());
    }

    fn open(&mut self, key: GroupKey) -> usize {
        self.groups.push(Group {
            key,
            members: Vec::new(),
            markable: 0,
            marked: 0,
        });
        self.groups.len() - 1
    }

    fn unfold(&mut self, folded: &BTreeSet<GroupKey>) {
        for (at, group) in self.groups.iter().enumerate() {
            self.lines.push(Line::Group(at));
            if !folded.contains(&group.key) {
                let members = group.members.iter().map(|&row| Line::Finding(row));
                self.lines.extend(members);
            }
        }
    }

    /// The group that holds `row`.
    pub fn group_of(&self, row: usize) -> Option<usize> {
        let groups = self.groups.iter();
        let mut holding = groups.enumerate();
        let found = holding.find(|(_, group)| group.members.contains(&row));
        found.map(|(at, _)| at)
    }
}
