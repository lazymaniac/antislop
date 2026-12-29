//! The size rules of a review, measured by the runtime without a model.

use super::inventory::size_id;
use super::{CheckResult, CheckStatus, FindingState, NewFinding, Origin, Resolved, Severity};
use crate::Result;
use crate::lean::code_size::{self, Effect, Limits, Place, Report, Rule, Unmeasured};
use crate::lean::{git, prompts};
use std::collections::HashSet;
use std::path::Path;

#[cfg(test)]
mod tests;

/// What the size rules found in one scope.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SizeReview {
    pub findings: Vec<NewFinding>,
    /// One result per rule, in the order of [`Rule::ALL`].
    pub checks: Vec<CheckResult>,
    /// Files of the scope whose functions could not be read.
    pub unmeasured: Vec<Unmeasured>,
}

/// Applies the size rules to the files of `resolved`, which `measured` covers.
pub fn size_review(
    repository: &Path,
    resolved: &Resolved,
    measured: Option<&Report>,
) -> Result<SizeReview> {
    let Some(report) = measured else {
        return Ok(SizeReview {
            checks: Rule::ALL.map(switched_off).into(),
            ..SizeReview::default()
        });
    };
    let findings: Vec<NewFinding> = report.places.iter().map(finding).collect();
    let source = holds_source(repository, resolved)?;
    let checks = Rule::ALL.map(|rule| check(rule, &findings, &report.unmeasured, source));
    Ok(SizeReview {
        checks: checks.into(),
        findings,
        unmeasured: report.unmeasured.clone(),
    })
}

/// The places over a limit in the files of `resolved` and the files that could
/// not be read; `None` when sizes are not measured.
pub fn measure_sizes(
    repository: &Path,
    resolved: &Resolved,
    limits: &Limits,
) -> Result<Option<Report>> {
    if !limits.enabled {
        return Ok(None);
    }
    measure_scope(repository, resolved, limits).map(Some)
}

/// Measures the whole snapshot and keeps what lies in the files of the scope,
/// so that these get exactly the result of the project.
fn measure_scope(dir: &Path, resolved: &Resolved, limits: &Limits) -> Result<Report> {
    let base = match &resolved.base {
        Some(base) => base.clone(),
        None => git::ok(dir, &["hash-object", "-t", "tree", "/dev/null"])?,
    };
    let mut report = code_size::measure(dir, &base, &resolved.commit, limits)?;
    // A measurement names paths from the repository root, a scope from `dir`.
    let prefix = git::project_prefix(dir)?;
    let files = scope_paths(resolved);
    let inside = |path: &mut String| {
        if let Some(below) = path.strip_prefix(&prefix) {
            *path = below.to_owned();
        }
        files.contains(path.as_str())
    };
    report.places.retain_mut(|place| inside(&mut place.path));
    report.unmeasured.retain_mut(|file| inside(&mut file.path));
    Ok(report)
}

fn scope_paths(resolved: &Resolved) -> HashSet<&str> {
    let files = resolved.files.iter();
    files.map(|file| file.path.as_str()).collect()
}

/// Whether any file of the scope is source code. Only when no name tells are
/// the contents read, for the scripts without an extension.
pub(super) fn holds_source(dir: &Path, resolved: &Resolved) -> Result<bool> {
    let paths = scope_paths(resolved);
    if paths.iter().any(|path| code_size::counts_as_code(path, "")) {
        return Ok(true);
    }
    let mut entries = git::tree_files(dir, &resolved.commit)?;
    entries.retain(|entry| paths.contains(entry.path.as_str()));
    let mut blobs = git::Blobs::open(dir)?;
    for entry in &entries {
        let text = blobs.text(&entry.id)?;
        if text.is_some_and(|text| code_size::counts_as_code(&entry.path, &text)) {
            return Ok(true);
        }
    }
    blobs.close()?;
    Ok(false)
}

fn finding(place: &Place) -> NewFinding {
    let (state, severity) = match place.effect {
        Effect::Fix => (FindingState::Open, Severity::Medium),
        Effect::Note => (FindingState::Note, Severity::Low),
    };
    let named = |name| format!(prompts::template!(SIZE_EVIDENCE), name = name);
    NewFinding {
        check: size_id(place.rule),
        origin: Origin::Measured,
        severity,
        state,
        path: Some(place.path.clone()),
        line: Some(place.line),
        end_line: None,
        function: place.function.clone(),
        problem: place.against_limit(),
        evidence: place.function.as_ref().map(named).unwrap_or_default(),
        suggestion: suggestion(place.rule).to_owned(),
    }
}

fn suggestion(rule: Rule) -> &'static str {
    match rule {
        Rule::FunctionLines => prompts::SIZE_SPLIT_FUNCTION,
        Rule::FileLines => prompts::SIZE_SPLIT_FILE,
        Rule::Nesting => prompts::SIZE_REDUCE_NESTING,
        Rule::Parameters => prompts::SIZE_GROUP_PARAMETERS,
        Rule::Branches => prompts::SIZE_REDUCE_BRANCHES,
        Rule::TrailingSpaces => prompts::SIZE_REMOVE_SPACES,
    }
}

/// Notes do not fail a rule, and a finding outweighs the lack of source code:
/// trailing spaces are also measured in files that are none.
fn check(
    rule: Rule,
    findings: &[NewFinding],
    unmeasured: &[Unmeasured],
    source: bool,
) -> CheckResult {
    let id = size_id(rule);
    let mut own = findings.iter().filter(|finding| finding.check == id);
    let (status, note) = if own.any(|finding| finding.state == FindingState::Open) {
        (CheckStatus::Failed, unmeasured_note(rule, unmeasured))
    } else if source {
        (CheckStatus::Passed, unmeasured_note(rule, unmeasured))
    } else {
        (CheckStatus::NotApplicable, prompts::SIZE_NO_SOURCE.into())
    };
    CheckResult {
        check: id,
        status,
        note,
    }
}

/// Names the unread files under the rules on functions; file lines and
/// trailing spaces are measured in them all the same.
fn unmeasured_note(rule: Rule, unmeasured: &[Unmeasured]) -> String {
    let on_functions = !matches!(rule, Rule::FileLines | Rule::TrailingSpaces);
    if !on_functions || unmeasured.is_empty() {
        return String::new();
    }
    let files = unmeasured.iter();
    let files: Vec<String> = files
        .map(|file| format!("{}: {}", file.path, file.reason))
        .collect();
    format!(
        prompts::template!(SIZE_NOTE_UNMEASURED),
        files = files.join("; ")
    )
}

fn switched_off(rule: Rule) -> CheckResult {
    CheckResult {
        check: size_id(rule),
        status: CheckStatus::SwitchedOff,
        note: String::new(),
    }
}
