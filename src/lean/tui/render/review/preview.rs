//! What the check of a scope found.

use super::super::super::review::{Preview, SkippedFile};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::rows::{Row, Rows, count, grouped};
use super::text::{fit_end, one_line};
use crate::lean::code_review::{Check, Source};
use crate::lean::tasks::work_kind_name;
use std::collections::BTreeMap;
use std::mem;
use unicode_width::UnicodeWidthStr;

/// How many paths and skipped files a preview lists.
const LISTED: usize = 5;
const ONE_AT_A_TIME: &str = "This project runs one agent at a time, so one reviewer works whatever you choose (single_agent in the configuration).";
/// What each source is called, by its [`Source::name`].
const SOURCES: [(&str, &str); 7] = [
    ("size", "size"),
    ("command", "project commands"),
    ("risk", "risks"),
    ("hygiene", "hygiene"),
    ("gate", "gates"),
    ("security", "security"),
    ("dependency", "dependencies"),
];

/// The numbers, some of the paths, what is left out and the checks.
pub(super) fn preview_rows(rows: &mut Rows, preview: &Preview, indent: usize, theme: &Theme) {
    let spaced = indent == 0;
    let gap = |rows: &mut Rows| {
        if spaced {
            rows.gap();
        }
    };
    numbers(rows, &sizes(preview), indent, theme);
    gap(rows);
    path_rows(rows, preview, indent, theme);
    let (unreadable, other): (Vec<_>, Vec<_>) =
        preview.skipped.iter().partition(|file| file.unreadable);
    for (files, what) in [(unreadable, "cannot be read"), (other, "skipped")] {
        if !files.is_empty() {
            gap(rows);
            skipped_rows(rows, &files, what, indent, theme);
        }
    }
    gap(rows);
    check_rows(rows, preview, indent, theme);
    if preview.one_at_a_time {
        gap(rows);
        rows.text(indent, ONE_AT_A_TIME, theme.warning());
    }
}

/// The files, their lines and what of them is not committed.
fn sizes(preview: &Preview) -> Vec<(u64, String)> {
    let noun = |number: u64, noun: &str| {
        let plural = if number == 1 { "" } else { "s" };
        (number, format!("{noun}{plural}"))
    };
    let pending = [(preview.uncommitted, "uncommitted"), (preview.new, "new")];
    let pending = pending.into_iter().filter_map(|(number, word)| {
        let number = number.filter(|number| *number > 0)?;
        Some((number, word.to_owned()))
    });
    let sizes = [noun(preview.files, "file"), noun(preview.lines, "line")];
    sizes.into_iter().chain(pending).collect()
}

/// Numbers with their words, as many in a row as fit.
fn numbers(rows: &mut Rows, numbers: &[(u64, String)], indent: usize, theme: &Theme) {
    let start = || {
        let mut row = Row::default();
        row.push(" ".repeat(indent), theme.text());
        row
    };
    let mut row = start();
    for (number, word) in numbers {
        let number = grouped(*number);
        let used = usize::from(row.width());
        let needed = number.width() + 1 + word.width();
        if used > indent && used + needed > rows.width {
            rows.push(mem::replace(&mut row, start()));
        }
        row.push(number, theme.title().add_modifier(Modifier::BOLD));
        row.push(format!(" {word}   "), theme.dim());
    }
    rows.push(row);
}

fn path_rows(rows: &mut Rows, preview: &Preview, indent: usize, theme: &Theme) {
    let room = rows.width.saturating_sub(indent);
    let shown = preview.paths.iter().take(LISTED);
    for path in shown.clone() {
        let path = fit_end(&one_line(path, theme), room, theme);
        rows.text(indent, &path, theme.text());
    }
    let more = preview.files.saturating_sub(shown.len() as u64);
    if more > 0 {
        rows.text(indent, &format!("and {} more", grouped(more)), theme.dim());
    }
}

fn skipped_rows(rows: &mut Rows, files: &[&SkippedFile], what: &str, indent: usize, theme: &Theme) {
    let title = format!("{} {what}", count(files.len() as u64, "file"));
    rows.text(indent, &title, theme.warning());
    for file in files.iter().take(LISTED) {
        let line = format!("{}: {}", file.path, file.reason);
        rows.text(indent + 2, &theme.clean(&line), theme.dim());
    }
    if files.len() > LISTED {
        let more = format!("and {} more", files.len() - LISTED);
        rows.text(indent + 2, &more, theme.dim());
    }
}

fn check_rows(rows: &mut Rows, preview: &Preview, indent: usize, theme: &Theme) {
    rows.text(indent, "Checks that will run", theme.title());
    let enabled = SOURCES.iter().filter_map(|(source, label)| {
        let number = preview.checks.get(*source).filter(|number| **number > 0)?;
        Some((*number, (*label).to_owned()))
    });
    let enabled: Vec<(u64, String)> = enabled.collect();
    numbers(rows, &enabled, indent, theme);
    if !preview.switched_off.is_empty() {
        let off = switched_off(&preview.switched_off);
        rows.text(indent, &format!("switched off: {off}"), theme.dim());
    }
}

/// "risks for writing (3), size (5)".
fn switched_off(checks: &[Check]) -> String {
    let mut groups = BTreeMap::new();
    for check in checks {
        *groups.entry(source_name(check.source)).or_insert(0) += 1;
    }
    let groups = groups
        .iter()
        .map(|(name, number)| format!("{name} ({number})"));
    groups.collect::<Vec<_>>().join(", ")
}

fn source_name(source: Source) -> String {
    let mut known = SOURCES.iter();
    let known = known.find(|(name, _)| *name == source.name());
    let label = known.map_or(source.name(), |(_, label)| label);
    match source {
        Source::Risk(kind) | Source::Gate(kind) => format!("{label} for {}", work_kind_name(kind)),
        Source::Size
        | Source::Command
        | Source::Hygiene
        | Source::Security
        | Source::Dependency => label.into(),
    }
}
