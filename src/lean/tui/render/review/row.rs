//! One line of the list, without the cursor's column.

use super::super::super::review::{Finding, Findings, Group, GroupKey, Grouping, Line};
use super::super::super::theme::Theme;
use super::rows::grouped;
use super::text::{fit_end, outcome_word};
use crate::lean::code_review::FindingState;
use unicode_width::UnicodeWidthStr;

/// Narrower than this, a line drops what it can do without.
pub(super) const NARROW: usize = 32;
/// From this width a group also says where its findings come from.
const ORIGIN_FROM: usize = 56;

pub(super) fn line_text(findings: &Findings, line: Line, width: usize, theme: &Theme) -> String {
    // The cursor takes one column.
    let room = width.saturating_sub(1);
    match line {
        Line::Group(at) => group_text(findings, &findings.index.groups[at], room, theme),
        Line::Finding(row) => finding_text(findings, &findings.listing.rows[row], room, theme),
    }
}

fn group_text(findings: &Findings, group: &Group, width: usize, theme: &Theme) -> String {
    let fold = theme.chrome(if findings.folded(&group.key) {
        "▸"
    } else {
        "▼"
    });
    let mark = group_mark(group);
    let left = format!("{fold} {mark} ");
    let right = group_counts(findings, group, width);
    let room = width.saturating_sub(left.width() + right.width() + 1);
    let title = group_title(findings, &group.key, room, theme);
    let gap = width.saturating_sub(left.width() + title.width() + right.width());
    format!("{left}{title}{}{right}", " ".repeat(gap))
}

fn group_mark(group: &Group) -> &'static str {
    match group.marked {
        _ if group.markable == 0 => "   ",
        0 => "[ ]",
        marked if marked == group.markable => "[x]",
        _ => "[-]",
    }
}

fn group_counts(findings: &Findings, group: &Group, width: usize) -> String {
    if width + 1 < NARROW {
        return String::new();
    }
    let count = if group.key == GroupKey::Outside {
        grouped(group.members.len() as u64)
    } else {
        let marked = grouped(group.marked as u64);
        format!("{marked} of {}", grouped(group.markable as u64))
    };
    let origin = shared_origin(findings, group).filter(|_| width >= ORIGIN_FROM);
    format!("{:<9} {count:>9}", origin.unwrap_or_default())
}

/// The origin of a group whose findings all have the same one.
fn shared_origin(findings: &Findings, group: &Group) -> Option<&'static str> {
    let origin = |&row: &usize| findings.listing.rows[row].origin;
    let first = group.members.first().map(origin)?;
    let shared = group.members.iter().all(|row| origin(row) == first);
    shared.then_some(first.name())
}

fn group_title(findings: &Findings, key: &GroupKey, room: usize, theme: &Theme) -> String {
    let title = match key {
        GroupKey::Check(id) => {
            let check = findings.checks.get(id);
            check.map_or_else(|| id.clone(), |check| check.title.clone())
        }
        GroupKey::File(Some(path)) => return fit_end(path, room, theme),
        GroupKey::File(None) => "no file".into(),
        GroupKey::Notes => "Notes: oversized tests and older code".into(),
        GroupKey::Outside => "Outside the scope".into(),
    };
    theme.fit(&title, room)
}

/// A checkbox, or why there is none.
fn mark_cell(findings: &Findings, finding: &Finding, narrow: bool) -> &'static str {
    match finding {
        _ if finding.state == FindingState::Outside => "   ",
        _ if finding.in_fix() && narrow => "fix",
        _ if finding.in_fix() => "in fix",
        _ if findings.marks.shown(finding) => "[x]",
        _ => "[ ]",
    }
}

fn finding_text(findings: &Findings, finding: &Finding, width: usize, theme: &Theme) -> String {
    let narrow = width + 1 < NARROW;
    let mark = mark_cell(findings, finding, narrow);
    let severity = finding.severity.name();
    let failed = outcome_word(finding).filter(|_| !finding.in_fix());
    let (head, tail) = if narrow {
        let letter = severity[..1].to_ascii_uppercase();
        // Twelve columns leave the path its end only with the word this short.
        let word = failed.map_or(" ", |word| &word[..4]);
        (format!("{mark}{letter}{word}"), String::new())
    } else {
        let tail = failed.map_or_else(String::new, |word| format!("  {word}"));
        // As wide as "in fix" and "critical", so that the paths line up.
        (format!("{mark:>6} {severity:<8} "), tail)
    };
    let room = width.saturating_sub(head.width() + tail.width());
    let place = place(findings, finding, room, theme);
    format!("{head}{place}{tail}")
}

/// Where a finding is; by file, its line and check, since the group names the
/// file.
fn place(findings: &Findings, finding: &Finding, room: usize, theme: &Theme) -> String {
    let own_file =
        findings.grouping == Grouping::File && matches!(finding.state, FindingState::Open);
    if !own_file {
        return fit_end(&finding.location(), room, theme);
    }
    let line = finding
        .line
        .map_or_else(|| "-".into(), |line| line.to_string());
    let check = findings.checks.get(&finding.check);
    let title = check.map_or(finding.check.as_str(), |check| &check.title);
    theme.fit(&format!("{line:<5} {title}"), room)
}
