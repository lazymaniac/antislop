//! What the check of a scope found.

use super::super::super::review::{Preview, SkippedFile};
use super::super::super::theme::Theme;
use super::rows::{Rows, count};
use crate::lean::code_review::{Check, Source};
use crate::lean::tasks::work_kind_name;
use std::collections::BTreeMap;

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

pub(super) fn preview_rows(rows: &mut Rows, preview: &Preview, theme: &Theme) {
    rows.text(1, &theme.chrome(&summary(preview)), theme.text());
    path_rows(rows, preview, theme);
    let (unreadable, other): (Vec<_>, Vec<_>) =
        preview.skipped.iter().partition(|file| file.unreadable);
    skipped_rows(rows, &unreadable, "cannot be read", theme);
    skipped_rows(rows, &other, "skipped", theme);
    check_rows(rows, preview, theme);
    if preview.one_at_a_time {
        rows.text(1, ONE_AT_A_TIME, theme.warning());
    }
}

fn summary(preview: &Preview) -> String {
    let pending = match (preview.uncommitted, preview.new) {
        (Some(uncommitted), Some(new)) => format!(": {uncommitted} uncommitted, {new} new"),
        _ => String::new(),
    };
    let commit = preview.commit.get(..7).unwrap_or(&preview.commit);
    format!(
        "{}, {}. Snapshot {commit}{pending}.",
        count(preview.files, "file"),
        count(preview.lines, "line"),
    )
}

fn path_rows(rows: &mut Rows, preview: &Preview, theme: &Theme) {
    let room = rows.width.saturating_sub(3);
    let shown = preview.paths.iter().take(LISTED);
    for path in shown.clone() {
        rows.text(3, &theme.fit(&theme.clean(path), room), theme.dim());
    }
    let more = preview.files.saturating_sub(shown.len() as u64);
    if more > 0 {
        rows.text(3, &format!("{more} more"), theme.faint());
    }
}

fn skipped_rows(rows: &mut Rows, files: &[&SkippedFile], what: &str, theme: &Theme) {
    if files.is_empty() {
        return;
    }
    let title = format!("{} {what}", count(files.len() as u64, "file"));
    rows.text(1, &title, theme.warning());
    for file in files.iter().take(LISTED) {
        let line = format!("{}: {}", file.path, file.reason);
        rows.text(3, &theme.clean(&line), theme.dim());
    }
    if files.len() > LISTED {
        rows.text(3, &format!("{} more", files.len() - LISTED), theme.faint());
    }
}

fn check_rows(rows: &mut Rows, preview: &Preview, theme: &Theme) {
    rows.text(1, "Checks that will run", theme.title());
    let enabled = SOURCES.iter().filter_map(|(source, label)| {
        let number = preview.checks.get(*source).filter(|number| **number > 0)?;
        Some(format!("{label} {number}"))
    });
    let enabled: Vec<String> = enabled.collect();
    rows.text(3, &enabled.join("   "), theme.text());
    if !preview.switched_off.is_empty() {
        let off = switched_off(&preview.switched_off);
        rows.text(3, &format!("switched off: {off}"), theme.dim());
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
