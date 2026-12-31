//! What a check agent and a confirm agent report, and whether it fits their
//! part of the review.

use super::types::TurnResult;
use crate::lean::code_review::{
    CheckResult, CheckStatus, FindingState, NewFinding, Origin, Part, PartFile, Severity,
    place_text,
};
use crate::{Result, invalid, require};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

mod decisions;
#[cfg(test)]
mod tests;

pub(super) use decisions::confirm_tool;
pub use decisions::{Decision, Tested};
use decisions::{decision_line, require_decisions};

/// The status of a gate that could not run its tools.
pub(crate) const NOT_RUN: &str = "not_run";

/// A finding as the `report_findings` tool takes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reported {
    check: String,
    severity: Severity,
    path: String,
    line: usize,
    end_line: usize,
    problem: String,
    evidence: String,
    suggestion: String,
}

pub(super) fn report_tool(args: &Value) -> Result<TurnResult> {
    Ok(TurnResult::CheckReport {
        checks: check_results(&args["checks"])?,
        findings: new_findings(&args["findings"])?,
    })
}

fn check_results(checks: &Value) -> Result<Vec<CheckResult>> {
    let checks = checks
        .as_object()
        .ok_or_else(|| invalid("checks: expected an object by check id"))?;
    let entries = checks.iter();
    entries.map(|(id, entry)| check_result(id, entry)).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answered {
    #[serde(default)]
    status: String,
    #[serde(default)]
    note: String,
}

fn check_result(id: &str, entry: &Value) -> Result<CheckResult> {
    let answered =
        Answered::deserialize(entry).map_err(|error| invalid(format!("checks.{id}: {error}")))?;
    let status = match answered.status.as_str() {
        "failed" => CheckStatus::Failed,
        "passed" => CheckStatus::Passed,
        "not_applicable" => CheckStatus::NotApplicable,
        NOT_RUN => CheckStatus::NotReached,
        _ => {
            return Err(invalid(format!(
                "checks.{id}.status: give failed, passed or not_applicable, or not_run for a gate"
            )));
        }
    };
    let note = answered.note.trim().to_owned();
    require(
        status != CheckStatus::NotApplicable || !note.is_empty(),
        &format!("checks.{id}: not_applicable needs a note with the reason from the files"),
    )?;
    require(
        status != CheckStatus::NotReached || !note.is_empty(),
        &format!("checks.{id}: not_run needs a note with the error as the tool gave it"),
    )?;
    Ok(CheckResult {
        check: id.to_owned(),
        status,
        note,
    })
}

fn new_findings(findings: &Value) -> Result<Vec<NewFinding>> {
    let reported: Vec<Reported> = serde_json::from_value(findings.clone())
        .map_err(|error| invalid(format!("findings: {error}")))?;
    let numbered = reported.into_iter().enumerate();
    numbered
        .map(|(index, entry)| new_finding(index, entry))
        .collect()
}

fn new_finding(index: usize, entry: Reported) -> Result<NewFinding> {
    require(
        !entry.problem.trim().is_empty() && !entry.evidence.trim().is_empty(),
        &format!("findings[{index}]: problem and evidence are required"),
    )?;
    require(
        1 <= entry.line && entry.line <= entry.end_line,
        &format!("findings[{index}]: give line from 1 and end_line not before line"),
    )?;
    Ok(NewFinding {
        check: entry.check,
        origin: Origin::Judged,
        severity: entry.severity,
        state: FindingState::Candidate,
        path: Some(entry.path),
        line: Some(entry.line),
        end_line: Some(entry.end_line),
        function: None,
        problem: entry.problem,
        evidence: entry.evidence,
        suggestion: entry.suggestion,
    })
}

impl TurnResult {
    /// One line per finding or decision, for the conversation.
    pub(super) fn judged_text(&self) -> String {
        let lines: Vec<String> = match self {
            Self::CheckReport { findings, .. } => findings.iter().map(finding_line).collect(),
            Self::Confirmation { decisions } => decisions.iter().map(decision_line).collect(),
            _ => Vec::new(),
        };
        lines.join("\n")
    }

    /// Refuses a check or confirm result that does not fit the agent's part.
    pub(crate) fn require_part(&self, part: &Part) -> Result<()> {
        match self {
            Self::CheckReport { checks, findings } => {
                require_checks(checks, part)?;
                require_run(checks, part)?;
                require_findings(checks, findings, part)
            }
            Self::Confirmation { decisions } => require_decisions(decisions, part),
            _ => Ok(()),
        }
    }
}

fn finding_line(finding: &NewFinding) -> String {
    let path = finding.path.as_deref().unwrap_or_default();
    let place = place_text(path, finding.line);
    format!("{} {place}: {}", finding.check, finding.problem)
}

/// Refuses a report on checks that are not those of the part.
pub(crate) fn require_own_checks<'a>(
    mut reported: impl Iterator<Item = &'a String>,
    own: &[String],
) -> Result<()> {
    match reported.find(|check| !own.contains(check)) {
        Some(other) => Err(invalid(format!(
            "checks.{other}: not a check of this part; report exactly: {}",
            own.join(", ")
        ))),
        None => Ok(()),
    }
}

fn require_checks(checks: &[CheckResult], part: &Part) -> Result<()> {
    require_own_checks(checks.iter().map(|entry| &entry.check), &part.checks)?;
    let reported = |id: &&String| checks.iter().any(|entry| entry.check == **id);
    let missing = part.checks.iter().filter(|id| !reported(id));
    let missing: Vec<&str> = missing.map(String::as_str).collect();
    require(
        missing.is_empty(),
        &format!(
            "checks: missing {}; give each check a status (failed, passed or not_applicable)",
            missing.join(", ")
        ),
    )
}

/// Only a gate runs tools, so only a gate can fail to run.
fn require_run(checks: &[CheckResult], part: &Part) -> Result<()> {
    let mut unrun = checks
        .iter()
        .filter(|entry| entry.status == CheckStatus::NotReached);
    match unrun.next() {
        Some(entry) if part.gate_files.is_none() => Err(invalid(format!(
            "checks.{}.status: not_run is for gates only; give failed, passed or not_applicable",
            entry.check
        ))),
        _ => Ok(()),
    }
}

/// Findings and `failed` statuses must name each other.
fn require_findings(checks: &[CheckResult], findings: &[NewFinding], part: &Part) -> Result<()> {
    for (index, finding) in findings.iter().enumerate() {
        require_failed_check(index, finding, checks)?;
        match &part.gate_files {
            Some(files) => require_reviewed(index, finding, files)?,
            None => require_inside(index, finding, part)?,
        }
    }
    require_no_trifle(findings, part)?;
    require_grouped(findings)?;
    let found = |id: &str| findings.iter().any(|finding| finding.check == id);
    let mut failed = checks
        .iter()
        .filter(|entry| entry.status == CheckStatus::Failed);
    match failed.find(|entry| !found(&entry.check)) {
        Some(entry) => Err(invalid(format!(
            "checks.{0}: failed without a finding; add a finding with check = {0} or change the status",
            entry.check
        ))),
        None => Ok(()),
    }
}

/// A review may leave findings of low severity out.
fn require_no_trifle(findings: &[NewFinding], part: &Part) -> Result<()> {
    let mut findings = findings.iter().enumerate();
    let trifle = findings.find(|(_, finding)| finding.severity == Severity::Low);
    match trifle.filter(|_| part.no_trifles) {
        Some((index, finding)) => Err(invalid(format!(
            "findings[{index}]: this review leaves low findings out; remove it, and set checks.{}.status to passed if nothing worse is left",
            finding.check
        ))),
        None => Ok(()),
    }
}

/// Small findings of one check in one file belong together.
fn require_grouped(findings: &[NewFinding]) -> Result<()> {
    let small = |finding: &&NewFinding| finding.severity == Severity::Low;
    let mut seen = HashSet::new();
    let again = findings
        .iter()
        .filter(small)
        .find(|finding| !seen.insert((&finding.check, &finding.path)));
    let Some(finding) = again else { return Ok(()) };
    Err(invalid(format!(
        "findings: {} has more than one low finding in {}; make them one that lists the other places in its evidence",
        finding.check,
        finding.path.as_deref().unwrap_or_default()
    )))
}

fn require_failed_check(index: usize, finding: &NewFinding, checks: &[CheckResult]) -> Result<()> {
    let id = &finding.check;
    let Some(check) = checks.iter().find(|entry| &entry.check == id) else {
        return Err(invalid(format!(
            "findings[{index}].check: {id} is not a check of this part"
        )));
    };
    require(
        check.status == CheckStatus::Failed,
        &format!(
            "findings[{index}]: check {id} is not failed; set checks.{id}.status to failed or remove this finding"
        ),
    )
}

/// A gate may name any file of the reviewed commit, at lines it has.
fn require_reviewed(
    index: usize,
    finding: &NewFinding,
    files: &HashMap<String, usize>,
) -> Result<()> {
    let path = finding.path.as_deref().unwrap_or_default();
    let Some(&lines) = files.get(path) else {
        return Err(invalid(format!(
            "findings[{index}].path: {path} is not a file of the reviewed commit"
        )));
    };
    let last = finding.end_line.unwrap_or_default();
    require(
        last <= lines,
        &format!("findings[{index}].end_line: {last} is past the end of {path}, line {lines}"),
    )
}

fn require_inside(index: usize, finding: &NewFinding, part: &Part) -> Result<()> {
    let path = finding.path.as_deref().unwrap_or_default();
    let files: Vec<String> = part.files.iter().map(PartFile::to_string).collect();
    let files = files.join("; ");
    require(
        part.files.iter().any(|file| file.path == path),
        &format!(
            "findings[{index}].path: {path} is not a file of this part; its files are: {files}"
        ),
    )?;
    let first = finding.line.unwrap_or_default();
    let last = finding.end_line.unwrap_or(first);
    require(
        part.files.iter().any(|file| file.covers(path, first, last)),
        &format!(
            "findings[{index}]: lines {first}-{last} of {path} are outside this part; its files are: {files}"
        ),
    )
}
