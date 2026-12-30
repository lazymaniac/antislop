//! The coverage list as groups and lines. It is built only when the results,
//! the findings, the skipped or reviewed files, the grouping, the filter or the
//! folds change.

use super::{Coverage, Key, Skipped};
use crate::lean::code_review::{CheckStatus, FindingState, Source};
use crate::lean::store::PartState;
use crate::lean::tasks::work_kind_name;
use crate::lean::tui::review::findings::{CheckMeta, Finding, Grouping, title_of};
use crate::lean::tui::review::reply::{CheckInfo, FileCheck, FileRow, ReviewInfo};
use std::collections::BTreeMap;

/// The groups in the order they are listed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupKey {
    Skipped,
    Summary,
    Size,
    Commands,
    Risks(&'static str),
    Hygiene,
    Security,
    Dependencies,
    Gates,
    Other,
    /// The checks whose result is not tied to one file.
    Scope,
    File(String),
}

impl GroupKey {
    fn of(source: Option<Source>) -> Self {
        match source {
            Some(Source::Size) => Self::Size,
            Some(Source::Command) => Self::Commands,
            Some(Source::Risk(kind)) => Self::Risks(work_kind_name(kind)),
            Some(Source::Hygiene) => Self::Hygiene,
            Some(Source::Gate(_)) => Self::Gates,
            Some(Source::Security) => Self::Security,
            Some(Source::Dependency) => Self::Dependencies,
            None => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A result of the whole review.
    Check { at: usize },
    /// What a check found in the file of the group.
    InFile(FileCheck),
    /// A skipped file.
    Skipped(usize),
    /// The written summary of the review.
    Summary,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The check or the path.
    pub name: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    pub rows: Vec<Row>,
    /// Every check of it is switched off.
    pub off: bool,
    pub folded: bool,
    /// The counts of the file the group is about.
    pub file: Option<FileRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Group(usize),
    /// A group and a row of it.
    Row(usize, usize),
}

/// What the index is built from, beside the tab's own state.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub review: &'a ReviewInfo,
    pub titles: &'a BTreeMap<String, CheckMeta>,
    pub findings: &'a [Finding],
}

type Groups = BTreeMap<GroupKey, Vec<Row>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    pub groups: Vec<Group>,
    pub lines: Vec<Line>,
}

impl Index {
    pub(super) fn build(view: View<'_>, tab: &Coverage) -> Self {
        let mut groups = Groups::new();
        skipped_rows(&mut groups, view.review, tab);
        summary_row(&mut groups, view.review, tab);
        match tab.grouping {
            Grouping::Check => check_rows(&mut groups, view, tab),
            Grouping::File => file_rows(&mut groups, view, tab),
        }
        Self::unfold(view.review, groups, tab)
    }

    fn unfold(review: &ReviewInfo, groups: Groups, tab: &Coverage) -> Self {
        let mut index = Self::default();
        for (at, (key, rows)) in groups.into_iter().enumerate() {
            let off = switched_off(review, &key);
            let file = counts(&key, &tab.files.rows);
            // Files and switched-off checks start folded.
            let folded = (off || file.is_some()) != tab.turned.contains(&key);
            index.lines.push(Line::Group(at));
            if !folded {
                index
                    .lines
                    .extend((0..rows.len()).map(|row| Line::Row(at, row)));
            }
            index.groups.push(Group {
                key,
                rows,
                off,
                folded,
                file,
            });
        }
        index
    }

    pub(super) fn key_of(&self, line: Line) -> Key {
        match line {
            Line::Group(at) => (self.groups[at].key.clone(), None),
            Line::Row(at, row) => {
                let group = &self.groups[at];
                (group.key.clone(), Some(group.rows[row].name.clone()))
            }
        }
    }

    /// The line of `key`; else of the same row in another group, else of its
    /// group.
    pub(super) fn line_of(&self, key: &Key) -> Option<usize> {
        let keys: Vec<Key> = self.lines.iter().map(|line| self.key_of(*line)).collect();
        let exact = keys.iter().position(|found| found == key);
        let moved = || {
            key.1.as_ref()?;
            keys.iter().position(|found| found.1 == key.1)
        };
        let group = || keys.iter().position(|found| found.0 == key.0);
        exact.or_else(moved).or_else(group)
    }

    pub(super) fn first_row(&self) -> usize {
        let row = |line: &Line| matches!(line, Line::Row(..));
        self.lines.iter().position(row).unwrap_or_default()
    }
}

/// Whether every check of the group is switched off, shown or not. No source
/// makes up the groups of files.
fn switched_off(review: &ReviewInfo, key: &GroupKey) -> bool {
    let results = review.results.iter();
    let mut of_group = results
        .filter(|check| GroupKey::of(check.source) == *key)
        .peekable();
    of_group.peek().is_some() && of_group.all(|check| check.status == CheckStatus::SwitchedOff)
}

fn counts(key: &GroupKey, files: &[FileRow]) -> Option<FileRow> {
    let GroupKey::File(path) = key else {
        return None;
    };
    let at = files.binary_search_by(|file| file.path.cmp(path));
    at.ok().map(|at| files[at].clone())
}

/// Unreadable files come first. A file left out was not reached.
fn skipped_rows(groups: &mut Groups, review: &ReviewInfo, tab: &Coverage) {
    if review.skipped == 0 || !tab.filter.admits(CheckStatus::NotReached) {
        return;
    }
    let Skipped::Listed(files) = &tab.skipped else {
        // The header says that they are being read, or why they could not be.
        groups.entry(GroupKey::Skipped).or_default();
        return;
    };
    let mut listed: Vec<usize> = (0..files.len()).collect();
    listed.sort_by_key(|&at| !files[at].unreadable);
    let listed = listed.into_iter();
    let matching = listed.filter(|&at| tab.filter.matches(&[&files[at].path, &files[at].reason]));
    let rows: Vec<Row> = matching
        .map(|at| Row {
            name: files[at].path.clone(),
            item: Item::Skipped(at),
        })
        .collect();
    if !rows.is_empty() {
        groups.insert(GroupKey::Skipped, rows);
    }
}

/// A written summary counts as passed, a missing one as not reached.
fn summary_row(groups: &mut Groups, review: &ReviewInfo, tab: &Coverage) {
    let Some(part) = review.written_summary() else {
        return;
    };
    let status = match part.state {
        PartState::Done => CheckStatus::Passed,
        _ => CheckStatus::NotReached,
    };
    let reason = part.reason.as_deref().unwrap_or_default();
    if tab.filter.admits(status) && tab.filter.matches(&["summary", reason]) {
        let row = Row {
            name: "summary".into(),
            item: Item::Summary,
        };
        groups.insert(GroupKey::Summary, vec![row]);
    }
}

fn matches(view: View<'_>, tab: &Coverage, check: &CheckInfo) -> bool {
    let title = title_of(view.titles, &check.check);
    let fields = [&check.check, title, &check.note];
    tab.filter.matches(&fields)
}

fn row(view: View<'_>, at: usize) -> Row {
    Row {
        name: view.review.results[at].check.clone(),
        item: Item::Check { at },
    }
}

/// Puts the wanted results under the group `group_of` names, if any.
fn result_rows(
    groups: &mut Groups,
    view: View<'_>,
    tab: &Coverage,
    group_of: impl Fn(&CheckInfo) -> Option<GroupKey>,
) {
    let results = view.review.results.iter().enumerate();
    let shown =
        results.filter(|(_, check)| tab.filter.admits(check.status) && matches(view, tab, check));
    for (at, check) in shown {
        if let Some(group) = group_of(check) {
            groups.entry(group).or_default().push(row(view, at));
        }
    }
}

fn check_rows(groups: &mut Groups, view: View<'_>, tab: &Coverage) {
    result_rows(groups, view, tab, |check| Some(GroupKey::of(check.source)));
    // A command's id is a hash, which orders nothing.
    if let Some(commands) = groups.get_mut(&GroupKey::Commands) {
        commands.sort_by_key(|row| view.titles.get(&row.name).map(|known| &known.title));
    }
}

/// The daemon chose the files and their checks; what belongs to no file stands
/// for the whole project.
fn file_rows(groups: &mut Groups, view: View<'_>, tab: &Coverage) {
    for file in &tab.files.rows {
        let mut checks: Vec<&FileCheck> = tab.files.checks_of(&file.path).iter().collect();
        checks.sort_by_key(|found| found.status.rank());
        let rows = checks.into_iter().map(|found| Row {
            name: found.check.clone(),
            item: Item::InFile(found.clone()),
        });
        groups.insert(GroupKey::File(file.path.clone()), rows.collect());
    }
    result_rows(groups, view, tab, |check| {
        of_no_file(view, check).then_some(GroupKey::Scope)
    });
}

/// Commands, gates, switched-off checks and failures that name no place.
fn of_no_file(view: View<'_>, check: &CheckInfo) -> bool {
    let judges_files = matches!(
        check.source,
        Some(
            Source::Size
                | Source::Risk(_)
                | Source::Hygiene
                | Source::Security
                | Source::Dependency
        )
    );
    let unplaced = || {
        let mut found = view.findings.iter();
        found.any(|finding| {
            let stands = finding.state != FindingState::Note;
            stands && finding.path.is_none() && finding.found_by(&check.check)
        })
    };
    !judges_files
        || check.status == CheckStatus::SwitchedOff
        || (check.status == CheckStatus::Failed && unplaced())
}
