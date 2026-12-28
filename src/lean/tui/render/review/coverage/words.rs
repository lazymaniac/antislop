//! The words for a state, and what a row says beside its title.

use super::super::super::super::review::{CheckInfo, FileRow};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::rows::count;
use crate::lean::code_review::{CheckStatus, Source};

pub(super) fn state_name(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Failed => "failed",
        CheckStatus::Passed => "passed",
        CheckStatus::NotApplicable => "n/a",
        CheckStatus::NotReached => "not reached",
        CheckStatus::SwitchedOff => "switched off",
    }
}

/// The mark, the word, the word on a narrow terminal and their style. Marks are
/// no states of their own: ASCII has too few of them to tell all apart.
pub(super) fn state_look(
    status: CheckStatus,
    theme: &Theme,
) -> (&'static str, &'static str, &'static str, Style) {
    let bold = |style: Style| style.add_modifier(Modifier::BOLD);
    match status {
        CheckStatus::Failed => ("✕", "FAILED", "FAIL", bold(theme.error())),
        CheckStatus::Passed => ("✓", "passed", "ok", theme.ok()),
        CheckStatus::NotApplicable => ("−", "n/a", "n/a", theme.dim()),
        CheckStatus::NotReached => ("?", "not reached", "?", bold(theme.warning())),
        CheckStatus::SwitchedOff => (" ", "switched off", "off", theme.metadata()),
    }
}

/// How often a failed check found something.
#[derive(Default)]
pub(super) struct Places {
    pub inside: u64,
    pub outside: u64,
    /// Those a fix removed, which the Findings tab does not list.
    pub fixed: u64,
    pub not_tested: u64,
    /// The Findings tab lists them under the other check.
    pub repeated: u64,
}

/// "12 places", with each other kind named apart.
pub(super) fn places(found: &Places) -> String {
    let apart = [
        (found.not_tested, "not tested"),
        (found.repeated, "also found by another check"),
        (found.fixed, "fixed"),
    ];
    let apart = apart.into_iter().filter(|(number, _)| *number > 0);
    let apart: Vec<String> = apart
        .map(|(number, kind)| format!("{number} {kind}"))
        .collect();
    let listed = match (found.inside, found.outside) {
        (0, 0) if !apart.is_empty() => None,
        (inside, 0) => Some(count(inside, "place")),
        (inside, outside) => Some(format!("{inside} in scope, {outside} outside")),
    };
    let said: Vec<String> = listed.into_iter().chain(apart).collect();
    said.join(", ")
}

/// The last line of a reason says what happened: a command's output ends with
/// its error.
pub(super) fn short_reason(note: &str) -> &str {
    let mut lines = note.lines().rev();
    let last = lines.find(|line| !line.trim().is_empty());
    last.unwrap_or_default().trim()
}

/// What a row says beside the title; `counted` are the places of a failure.
pub(super) fn note(status: CheckStatus, reason: &str, counted: &str) -> String {
    let reason = short_reason(reason);
    match status {
        CheckStatus::SwitchedOff => "in antislop.toml".into(),
        CheckStatus::NotReached if reason.is_empty() => "not run yet".into(),
        CheckStatus::Failed => {
            let said = [counted, reason].into_iter();
            let said: Vec<&str> = said.filter(|part| !part.is_empty()).collect();
            said.join("; ")
        }
        _ => reason.into(),
    }
}

/// The note of a result of the whole review, with the files it has not reached.
pub(super) fn check_note(check: &CheckInfo) -> String {
    // A command's note repeats the counts and names its log.
    let repeated = check.status == CheckStatus::Failed && check.source == Some(Source::Command);
    let reason = if repeated { "" } else { &check.note };
    let number = |state: &str| check.findings.get(state).copied().unwrap_or_default();
    let counted = places(&Places {
        inside: number("open"),
        outside: number("outside"),
        fixed: number("fixed"),
        not_tested: number("not_checked"),
        repeated: number("repeated"),
    });
    let said = note(check.status, reason, &counted);
    match check.files_left {
        0 => said,
        left if said.is_empty() => format!("{} left", count(left, "file")),
        left => format!("{said}, {} left", count(left, "file")),
    }
}

/// What a file row says of its checks, and the result that stands for them.
pub(super) fn summary(file: &FileRow) -> (String, CheckStatus) {
    let clean = file.passed + file.not_applicable;
    match (file.failed, file.not_reached) {
        (0, 0) => {
            let said = format!("no findings, {}", count(clean, "check"));
            (said, CheckStatus::Passed)
        }
        (0, left) => {
            let said = format!("{} not reached", count(left, "check"));
            (said, CheckStatus::NotReached)
        }
        (failed, 0) => (format!("{failed} failed"), CheckStatus::Failed),
        (failed, left) => {
            let said = format!("{failed} failed, {left} not reached");
            (said, CheckStatus::Failed)
        }
    }
}
