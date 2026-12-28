//! What the agent that writes the summary of a review of a change is told. The
//! findings and the coverage come from agents and the project, so they are data.

use super::indexed_file_list;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::code_review::{Check, CheckResult, CheckStatus, FindingState, Outcome};
use crate::lean::code_review::{PartFile, Skipped, check_title, place_text};
use crate::lean::store::ReviewFinding;
use crate::lean::{prompts, tasks};
use std::collections::BTreeMap;

/// A finished review of the change that `commit` holds.
pub(in crate::lean) struct Summarised<'a> {
    pub dir: &'a str,
    /// What the change is compared with; a first commit has nothing.
    pub base: Option<&'a str>,
    pub commit: &'a str,
    /// The changed files.
    pub files: &'a [PartFile],
    /// The findings that were not rejected, in the order of their numbers.
    pub findings: &'a [ReviewFinding],
    pub checks: &'a [Check],
    /// One result per check.
    pub results: &'a [CheckResult],
    /// For each check the number of files it has still to reach.
    pub files_left: &'a BTreeMap<&'a str, u64>,
    pub skipped: &'a [Skipped],
}

pub(in crate::lean) fn summary_prompt(review: &Summarised<'_>, inputs: &mut TurnInputs) -> String {
    let findings = inputs.block(
        prompts::SUMMARY_FINDINGS_LABEL,
        &finding_list(review.findings),
        ReadFor::Summary,
    );
    let unreached = inputs.block(
        prompts::SUMMARY_UNREACHED_LABEL,
        &unreached_list(review),
        ReadFor::Summary,
    );
    format!(
        prompts::template!(SUMMARY_AGENT_PROMPT),
        dir = review.dir,
        read_only = tasks::READ_ONLY_REVIEW,
        change = change(review),
        files = indexed_file_list(review.files, inputs),
        findings = findings,
        unreached = unreached,
    )
}

fn change(review: &Summarised<'_>) -> String {
    let commit = review.commit;
    let Some(base) = review.base else {
        return format!(prompts::template!(SUMMARY_FIRST_COMMIT), commit = commit);
    };
    let range = tasks::review_range(base, Some(commit));
    format!(
        prompts::template!(SUMMARY_CHANGE),
        base = base,
        commit = commit,
        range = range
    )
}

fn finding_list(findings: &[ReviewFinding]) -> String {
    if findings.is_empty() {
        return prompts::SUMMARY_NO_FINDINGS.into();
    }
    let lines: Vec<String> = findings.iter().map(finding_line).collect();
    lines.join("\n")
}

fn finding_line(finding: &ReviewFinding) -> String {
    let place = match &finding.path {
        Some(path) => place_text(path, finding.line),
        None => prompts::SUMMARY_NO_PLACE.into(),
    };
    let fixed = match finding.outcome {
        Some(Outcome::Fixed) => ", fixed since",
        _ => "",
    };
    let state = match finding.state {
        FindingState::NotChecked => prompts::SUMMARY_NOT_CHECKED,
        state => state.name(),
    };
    format!(
        prompts::template!(SUMMARY_FINDING),
        number = finding.number,
        severity = finding.severity.name(),
        state = state,
        fixed = fixed,
        place = place,
        problem = one_line(&finding.problem)
    )
}

/// Every check and file the review did not reach, and the checks it left out.
fn unreached_list(review: &Summarised<'_>) -> String {
    let results = review.results.iter();
    let mut lines: Vec<String> = results
        .filter_map(|result| unreached_line(review, result))
        .collect();
    lines.extend(switched_off(review));
    lines.extend(review.skipped.iter().map(left_out_line));
    if lines.is_empty() {
        return prompts::SUMMARY_NOTHING_UNREACHED.into();
    }
    lines.join("\n")
}

fn unreached_line(review: &Summarised<'_>, result: &CheckResult) -> Option<String> {
    let left = review.files_left.get(result.check.as_str());
    let left = left.copied().unwrap_or_default();
    let reason = match result.status {
        CheckStatus::NotReached if result.note.is_empty() => prompts::SUMMARY_NOT_RUN.into(),
        CheckStatus::NotReached => one_line(&result.note),
        CheckStatus::SwitchedOff => return None,
        _ if left > 0 => format!(prompts::template!(SUMMARY_FILES_LEFT), files = left),
        _ => return None,
    };
    Some(format!(
        prompts::template!(SUMMARY_UNREACHED_CHECK),
        check = named(review.checks, &result.check),
        reason = reason
    ))
}

fn switched_off(review: &Summarised<'_>) -> Option<String> {
    let off = review.results.iter();
    let off = off.filter(|result| result.status == CheckStatus::SwitchedOff);
    let off: Vec<&str> = off.map(|result| result.check.as_str()).collect();
    let listed = || {
        format!(
            prompts::template!(SUMMARY_SWITCHED_OFF),
            checks = off.join(", ")
        )
    };
    (!off.is_empty()).then(listed)
}

fn left_out_line(file: &Skipped) -> String {
    let kind = if file.unreadable {
        "unreadable"
    } else {
        "skipped"
    };
    format!(
        prompts::template!(SUMMARY_LEFT_OUT),
        kind = kind,
        path = file.path,
        reason = one_line(&file.reason)
    )
}

/// A check by its id and what it is called.
fn named(checks: &[Check], id: &str) -> String {
    let Some(check) = checks.iter().find(|check| check.id == id) else {
        return id.to_owned();
    };
    let title = check_title(id, Some(check.source), &check.text);
    match title.starts_with(id) {
        true => title,
        false => format!("{id} {title}"),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
