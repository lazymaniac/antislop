//! A command part: one project check, run by the runtime on the reviewed
//! commit in a checkout of its own, never in the user's files.

use super::job::Job;
use super::slot::Slot;
use crate::lean::code_review::{CheckResult, CheckStatus, FindingState, NewFinding, Origin};
use crate::lean::code_review::{Checkout, Lookup, Place, Severity, places};
use crate::lean::code_review::{comparable_line, is_span_or_source, names_only_a_place};
use crate::lean::core::task::verification::Check;
use crate::lean::store::{CodeReview, FindingText, PartDone, ReviewPart};
use crate::lean::tui::sanitize;
use crate::lean::*;
use std::collections::HashSet;
use std::fs;

/// Lines of evidence before and after the line that names a place.
const BEFORE: usize = 3;
const AFTER: usize = 6;
/// Longest line of evidence, in characters.
const LINE: usize = 200;
/// Longest problem taken from the output, and longest end of it kept as the
/// evidence of a finding without place.
const TEXT: usize = 2000;
/// Short enough to stay whole in the note of a check that was not reached.
const NOTE_TAIL: usize = 200;

/// What one command did on a commit.
pub(super) struct Ran<'a> {
    command: &'a str,
    pub check: Check,
    /// Output of a command that did not pass, without control sequences.
    pub output: String,
}

/// `Err` leaves the part to be run again: the command was stopped or did not
/// run to an exit of its own.
pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let (check, command) = named(&job.review, part)?;
    let ran = ran(&job.slot, &job.repository, &job.review.snapshot, command)?;
    match ran.check.exit {
        Some(0) => Ok(done(check, CheckStatus::Passed, String::new(), Vec::new())),
        _ => failed(job, check, &ran),
    }
}

/// Runs `command` on `commit`, or takes its recorded pass. `Ok` is a command
/// that ran to an exit of its own.
pub(super) fn ran<'a>(
    slot: &Slot,
    repository: &Path,
    commit: &str,
    command: &'a str,
) -> Result<Ran<'a>> {
    let Some((check, output)) = execute(slot, repository, commit, command)? else {
        return Err(Error::Invalid("the command was stopped".into()));
    };
    let ran = Ran {
        command,
        check,
        output,
    };
    match ran.check.exit {
        // The shell could not run it, or a signal ended it.
        None | Some(126 | 127) => Err(not_reached(&ran)),
        Some(_) => Ok(ran),
    }
}

/// The check of a command part and the command it stands for.
fn named<'a>(review: &'a CodeReview, part: &ReviewPart) -> Result<(&'a str, &'a str)> {
    let mut inventory = review.inventory.iter();
    let known = inventory.find(|check| part.checks.contains(&check.id));
    let missing = || Error::Invalid("this command part names no command".into());
    let known = known.ok_or_else(missing)?;
    Ok((&known.id, &known.text))
}

/// Holds the verification lock until the output is read: it guards the shared
/// checkout, which is switched by force, and the log, which the next run of
/// the same tree overwrites. `None` after a stop.
fn execute(
    slot: &Slot,
    repository: &Path,
    commit: &str,
    command: &str,
) -> Result<Option<(Check, String)>> {
    let (core, cancel) = (&slot.core, &slot.cancel);
    let Some(_running) = mail::lock_cancellable(&core.locks.verifying, cancel) else {
        return Ok(None);
    };
    let tree = git::tree_identity(repository, commit)?;
    // Only a pass is reused: what did not pass may do so now.
    if let Some(check) = core.recorded_check(&tree, command)?.filter(Check::passed) {
        return Ok(Some((check, String::new())));
    }
    let checkout = git::cancelled_by(cancel, || core.baseline_checkout(repository, commit));
    let checkout = match checkout {
        Err(Error::Cancelled) => return Ok(None),
        checkout => checkout?,
    };
    let Some(check) = core.run_check(&tree, command, &checkout, cancel)? else {
        return Ok(None);
    };
    let output = read_output(&check.log)?;
    Ok(Some((check, output)))
}

/// The log as text to show. Lines are cleaned one by one, so that a broken
/// sequence hides no more than its line.
fn read_output(log: &Path) -> Result<String> {
    let bytes = fs::read(log)?;
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    let lines: Vec<String> = text.split(['\n', '\r']).map(sanitize).collect();
    Ok(lines.join("\n").trim_end().to_owned())
}

fn not_reached(ran: &Ran<'_>) -> Error {
    Error::Invalid(format!(
        prompts::template!(COMMAND_NOT_REACHED),
        status = ran.check.status(),
        log = ran.check.log.display(),
        tail = agent::clip_tail(&ran.output, NOTE_TAIL)
    ))
}

fn failed(job: &Job, check: &str, ran: &Ran<'_>) -> Result<PartDone> {
    let lines: Vec<&str> = ran.output.lines().collect();
    let scope = job.review.files_in_full();
    let scope: HashSet<&str> = scope.map(|file| file.path.as_str()).collect();
    let snapshot = &job.review.snapshot;
    let named = in_checkout(&job.slot.core, &job.repository, snapshot, |checkout| {
        places(&ran.output, checkout)
    })?;
    let finding = |place: &Place| placed(check, &lines, place, &scope);
    let mut findings: Vec<NewFinding> = named.iter().map(finding).collect();
    let states = findings.iter().map(|finding| finding.state);
    let outside = states.filter(|state| *state == FindingState::Outside);
    let outside = outside.count();
    let note = format!(
        prompts::template!(COMMAND_PLACES),
        status = ran.check.status(),
        inside = findings.len() - outside,
        outside = outside,
        log = ran.check.log.display()
    );
    if findings.is_empty() {
        findings.push(unplaced(check, ran));
    }
    Ok(done(check, CheckStatus::Failed, note, findings))
}

/// Hands `read` the files of `commit` and where a command ran on it.
fn in_checkout<T>(
    core: &Core,
    repository: &Path,
    commit: &str,
    read: impl FnOnce(&Checkout<'_>) -> T,
) -> Result<T> {
    let files = git::tree_regular_paths(repository, commit)?;
    let prefix = git::project_prefix(repository)?;
    let checkout = core.baseline_path();
    // Tools print the path they were started in or the one it links to.
    let roots = [checkout.canonicalize()?, checkout];
    let roots = roots.map(|root| root.to_string_lossy().into_owned());
    let checkout = Checkout {
        roots: &roots,
        prefix: &prefix,
        files: &files,
    };
    Ok(read(&checkout))
}

/// A finding that named a place in a file.
pub(super) struct Reported<'a> {
    pub path: &'a str,
    pub text: &'a FindingText,
}

/// The line at which `ran`, a run on `commit`, still has the message of
/// `finding`.
pub(super) fn line_still_reported(
    slot: &Slot,
    repository: &Path,
    commit: &str,
    finding: &Reported<'_>,
    ran: &Ran<'_>,
) -> Result<Option<usize>> {
    let lines: Vec<&str> = ran.output.lines().collect();
    in_checkout(&slot.core, repository, commit, |checkout| {
        let lookup = Lookup::new(checkout);
        let named = lookup.each_place(&ran.output).into_iter();
        let mut at_path = named.filter(|place| place.path == finding.path);
        let same = at_path.find(|place| same_message(finding, &lines, place.output_line, &lookup));
        same.map(|place| place.line)
    })
}

/// Whether `lines[at]` reports what `finding` did: the same line without what
/// differs between runs and, where that line is the place alone, the same
/// message above it.
fn same_message(finding: &Reported<'_>, lines: &[&str], at: usize, lookup: &Lookup<'_>) -> bool {
    let plain = |text: &str| lookup.unify_spellings(text, finding.path);
    let stable = |text: &str| comparable_line(&plain(text), finding.path);
    let line = message(lines, at);
    let problem = finding.text.problem.as_str();
    if stable(&line) != stable(problem) {
        return false;
    }
    if !names_only_a_place(&plain(&line), finding.path) {
        return true;
    }
    // The evidence of a finding holds the lines above the one it took.
    let evidence = finding.text.evidence.lines();
    let above: Vec<&str> = evidence.take_while(|held| !quotes(problem, held)).collect();
    let told = message_above(&above).map(|at| stable(above[at]));
    let found = message_above(&lines[..at]).map(|at| short(lines[at]));
    // The cut of a long line takes a line of its own in the evidence.
    let found = found.as_deref().and_then(|cut| cut.lines().next());
    told == found.map(stable)
}

/// Whether `held`, a line of evidence, is the one `problem` quotes. A long line
/// is cut shorter in the evidence than in the problem.
fn quotes(problem: &str, held: &str) -> bool {
    let cut = held.chars().count() == LINE && problem.starts_with(held.trim_start());
    cut || held.trim() == problem
}

/// Where the message of a diagnostic stands above its place.
fn message_above(above: &[&str]) -> Option<usize> {
    above.iter().rposition(|line| !is_span_or_source(line))
}

/// The problem a finding takes from the output line that names its place.
fn message(lines: &[&str], at: usize) -> String {
    agent::clip(lines[at].trim(), TEXT)
}

fn placed(check: &str, lines: &[&str], place: &Place, scope: &HashSet<&str>) -> NewFinding {
    let problem = message(lines, place.output_line);
    NewFinding {
        state: FindingState::open_or_outside(scope.contains(place.path.as_str())),
        path: Some(place.path.clone()),
        line: Some(place.line),
        ..finding(check, problem, excerpt(lines, place.output_line))
    }
}

/// The lines around the one that names a place, after its message where that
/// stands farther above.
fn excerpt(lines: &[&str], at: usize) -> String {
    let start = at.saturating_sub(BEFORE);
    let end = lines.len().min(at + AFTER + 1);
    // Only the message: a long source excerpt in between would be copied into
    // every finding below it.
    let message = message_above(&lines[..at]).filter(|message| *message < start);
    let kept = message.into_iter().chain(start..end);
    let lines: Vec<String> = kept.map(|at| short(lines[at])).collect();
    lines.join("\n")
}

/// A line as the evidence of a finding holds it.
fn short(line: &str) -> String {
    agent::clip(line, LINE)
}

/// The one finding of a failure that names no place.
fn unplaced(check: &str, ran: &Ran<'_>) -> NewFinding {
    let problem = format!(
        prompts::template!(COMMAND_UNPLACED),
        command = ran.command,
        status = ran.check.status(),
        log = ran.check.log.display()
    );
    finding(check, problem, agent::clip_tail(&ran.output, TEXT))
}

fn finding(check: &str, problem: String, evidence: String) -> NewFinding {
    NewFinding {
        check: check.to_owned(),
        origin: Origin::Command,
        severity: Severity::High,
        state: FindingState::Open,
        path: None,
        line: None,
        end_line: None,
        function: None,
        problem,
        evidence,
        suggestion: String::new(),
    }
}

fn done(check: &str, status: CheckStatus, note: String, findings: Vec<NewFinding>) -> PartDone {
    let result = CheckResult {
        check: check.to_owned(),
        status,
        note,
    };
    PartDone {
        results: vec![result],
        findings,
        text: None,
    }
}

#[cfg(test)]
mod tests;
