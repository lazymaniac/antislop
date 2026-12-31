//! One line of the list, without the cursor's column.

use super::super::super::review::{Finding, Findings, Group, GroupKey, Grouping, Line, title_of};
use super::super::super::theme::Theme;
use super::super::super::{Modifier, Span, Style};
use super::rows::grouped;
use super::text::{fit_end, severity_letter, severity_style};
use crate::lean::code_review::FindingState;
use unicode_width::UnicodeWidthStr;

/// Narrower than this, a line drops what it can do without.
pub(super) const NARROW: usize = 32;
/// From this width a group also says where its findings come from.
const ORIGIN_FROM: usize = 56;

pub(super) type Spans = Vec<Span<'static>>;

pub(super) fn line_spans(findings: &Findings, line: Line, width: usize, theme: &Theme) -> Spans {
    // The cursor takes one column.
    let room = width.saturating_sub(1);
    match line {
        Line::Group(at) => group_spans(findings, &findings.index.groups[at], room, theme),
        Line::Finding(row) => finding_spans(findings, &findings.listing.rows[row], room, theme),
    }
}

fn group_spans(findings: &Findings, group: &Group, width: usize, theme: &Theme) -> Spans {
    let fold = theme.chrome(if findings.folded(&group.key) {
        "▸"
    } else {
        "▼"
    });
    let fold = format!("{fold} ");
    let mark = format!("{} ", group_mark(group));
    let left = fold.width() + mark.width();
    let right = group_counts(findings, group, width);
    let room = width.saturating_sub(left + right.width() + 1);
    let title = group_title(findings, &group.key, room, theme);
    let gap = width.saturating_sub(left + title.width() + right.width());
    let bold = theme.title().add_modifier(Modifier::BOLD);
    vec![
        Span::styled(fold, theme.dim()),
        Span::styled(mark, mark_style(group.marked > 0, theme)),
        Span::styled(title, bold),
        Span::styled(format!("{}{right}", " ".repeat(gap)), theme.dim()),
    ]
}

pub(in crate::lean::tui::render) fn mark_style(marked: bool, theme: &Theme) -> Style {
    match marked {
        true => theme.accent(),
        false => theme.dim(),
    }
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
        GroupKey::Check(id) => title_of(&findings.checks, id),
        GroupKey::File(Some(path)) => return fit_end(path, room, theme),
        GroupKey::File(None) => "no file",
        GroupKey::NotChecked => "Could not be tested: please judge them",
        GroupKey::Notes => "Notes: oversized tests and older code",
        GroupKey::Outside => "Outside the scope",
    };
    theme.fit(title, room)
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

/// The first column and the width of a line's checkbox with the free columns
/// beside it, which a finger needs. The cursor's column is the first of all.
pub(super) fn mark_columns(findings: &Findings, line: Line, width: u16) -> Option<(u16, u16)> {
    match line {
        Line::Group(at) => (findings.index.groups[at].markable > 0).then_some((3, 4)),
        Line::Finding(row) => {
            let narrow = usize::from(width) < NARROW;
            let markable = findings.listing.rows[row].markable();
            markable.then_some((0, if narrow { 4 } else { 8 }))
        }
    }
}

fn finding_spans(findings: &Findings, finding: &Finding, width: usize, theme: &Theme) -> Spans {
    let narrow = width + 1 < NARROW;
    let mark = mark_cell(findings, finding, narrow);
    let failed = finding.outcome_word().filter(|_| !finding.in_fix());
    // The mark is as wide as "in fix" and the severity as "critical", so that
    // the paths line up. Twelve columns leave the path its end only with short
    // words.
    let (mark, severity, tail) = if narrow {
        let letter = severity_letter(finding.severity);
        let word = failed.map_or(" ", |word| &word[..4]);
        (mark.to_owned(), format!("{letter}{word}"), String::new())
    } else {
        let severity = format!(" {:<8} ", finding.severity.name());
        let tail = failed.map_or_else(String::new, |word| format!("  {word}"));
        (format!("{mark:>6}"), severity, tail)
    };
    let used = mark.width() + severity.width() + tail.width();
    let marked = findings.marks.shown(finding) || finding.in_fix();
    let mut spans = vec![
        Span::styled(mark, mark_style(marked, theme)),
        Span::styled(severity, severity_style(finding.severity, theme)),
    ];
    spans.extend(place(findings, finding, width.saturating_sub(used), theme));
    spans.push(Span::styled(tail, theme.err()));
    spans
}

/// A path whose directories step back behind the name of the file.
pub(super) fn path_spans(path: &str, theme: &Theme) -> Spans {
    let name = path.rfind('/').map_or(0, |slash| slash + 1);
    let (directory, name) = path.split_at(name);
    vec![
        Span::styled(directory.to_owned(), theme.dim()),
        Span::styled(name.to_owned(), theme.text()),
    ]
}

/// Where a finding is; by file, its line and check, since the group names the
/// file.
fn place(findings: &Findings, finding: &Finding, room: usize, theme: &Theme) -> Spans {
    let own_file =
        findings.grouping == Grouping::File && matches!(finding.state, FindingState::Open);
    if !own_file {
        return path_spans(&fit_end(&finding.location(), room, theme), theme);
    }
    let line = finding
        .line
        .map_or_else(|| "-".into(), |line| line.to_string());
    let title = title_of(&findings.checks, &finding.check);
    let text = theme.fit(&format!("{line:<5} {title}"), room);
    vec![Span::styled(text, theme.text())]
}
