//! A command part: one project check, run by the runtime on the reviewed
//! commit in a checkout of its own, never in the user's files.

use super::job::Job;
use crate::lean::code_review::{CheckResult, CheckStatus, FindingState, NewFinding, Origin};
use crate::lean::code_review::{Checkout, Place, Severity, places};
use crate::lean::core::task::verification::Check;
use crate::lean::git::{TreeFile, tree_files};
use crate::lean::store::{CodeReview, PartDone, PartKind, ReviewPart};
use crate::lean::tui::sanitize;
use crate::lean::*;
use std::collections::HashSet;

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

/// What one command did on the reviewed commit.
struct Ran<'a> {
    command: &'a str,
    check: Check,
    /// Output of a command that did not pass, without control sequences.
    output: String,
}

/// `Err` leaves the part to be run again: the command was stopped or did not
/// run to an exit of its own.
pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let (check, command) = named(&job.review, part)?;
    let Some((ended, output)) = execute(job, command)? else {
        return Err(Error::Invalid("the command was stopped".into()));
    };
    let ran = Ran {
        command,
        check: ended,
        output,
    };
    match ran.check.exit {
        Some(0) => Ok(done(check, CheckStatus::Passed, String::new(), Vec::new())),
        // The shell could not run it, or a signal ended it.
        None | Some(126 | 127) => Err(not_reached(&ran)),
        Some(_) => failed(job, check, &ran),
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
fn execute(job: &Job, command: &str) -> Result<Option<(Check, String)>> {
    let (core, cancel) = (&job.slot.core, &*job.slot.cancel);
    let Some(_running) = mail::lock_cancellable(&core.locks.verifying, cancel) else {
        return Ok(None);
    };
    let snapshot = &job.review.snapshot;
    let tree = git::tree_identity(&job.project, snapshot)?;
    // Only a pass is reused: what did not pass may do so now.
    if let Some(check) = core.recorded_check(&tree, command)?.filter(Check::passed) {
        return Ok(Some((check, String::new())));
    }
    let checkout = core.baseline_checkout(&job.project, snapshot)?;
    let Some(check) = core.run_check(&tree, command, &checkout, cancel)? else {
        return Ok(None);
    };
    let output = read_output(&check.log)?;
    Ok(Some((check, output)))
}

/// The log as text to show. Lines are cleaned one by one, so that a broken
/// sequence hides no more than its line.
fn read_output(log: &Path) -> Result<String> {
    let bytes = std::fs::read(log)?;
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
    let scope = scope_files(&job.review);
    let named = named_places(job, &ran.output)?;
    let finding = |place: &Place| placed(check, &lines, place, &scope);
    let mut findings: Vec<NewFinding> = named.iter().map(finding).collect();
    let states = findings.iter().map(|finding| finding.state);
    let outside = states.filter(|state| *state == FindingState::Outside);
    let outside = outside.count();
    let note = format!(
        prompts::template!(COMMAND_PLACES),
        status = ran.check.status(),
        inside = findings.len() - outside,
        outside = outside
    );
    if findings.is_empty() {
        findings.push(unplaced(check, ran));
    }
    Ok(done(check, CheckStatus::Failed, note, findings))
}

/// The places the output names in the files of the reviewed commit.
fn named_places(job: &Job, output: &str) -> Result<Vec<Place>> {
    let files = tree_files(&job.project, &job.review.snapshot)?.into_iter();
    let files = files.filter(TreeFile::is_file).map(|file| file.path);
    let prefix = git::ok(&job.project, &["rev-parse", "--show-prefix"])?;
    let checkout = job.slot.core.baseline_path();
    // Tools print the path they were started in or the one it links to.
    let roots = [checkout.canonicalize()?, checkout];
    let roots = roots.map(|root| root.to_string_lossy().into_owned());
    let checkout = Checkout {
        roots: &roots,
        prefix: &prefix,
        files: &files.collect(),
    };
    Ok(places(output, &checkout))
}

/// The size part lists every file of the scope.
fn scope_files(review: &CodeReview) -> HashSet<&str> {
    let parts = review.parts.iter();
    let size = parts.filter(|part| part.kind == PartKind::Size);
    let files = size.flat_map(|part| &part.files);
    files.map(|file| file.path.as_str()).collect()
}

fn placed(check: &str, lines: &[&str], place: &Place, scope: &HashSet<&str>) -> NewFinding {
    let problem = agent::clip(lines[place.output_line].trim(), TEXT);
    let state = match scope.contains(place.path.as_str()) {
        true => FindingState::Open,
        false => FindingState::Outside,
    };
    NewFinding {
        state,
        path: Some(place.path.clone()),
        line: Some(place.line),
        ..finding(check, problem, excerpt(lines, place.output_line))
    }
}

/// The lines around the one that names a place.
fn excerpt(lines: &[&str], at: usize) -> String {
    let end = lines.len().min(at + AFTER + 1);
    let around = lines[at.saturating_sub(BEFORE)..end].iter();
    let short: Vec<String> = around.map(|line| agent::clip(line, LINE)).collect();
    short.join("\n")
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
