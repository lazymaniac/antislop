//! What a check agent and a confirm agent are told. Prompts name files and
//! line ranges; the agents read the contents in their checkout.

use super::{Check, CheckResult, CheckStatus, NewFinding, PartFile};
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::code_size::{self, Place, Report, Unmeasured};
use crate::lean::{prompt_context, prompts, tasks};
use serde::Serialize;

mod summary;
#[cfg(test)]
mod tests;

pub(in crate::lean) use summary::{Summarised, summary_prompt};

/// The hygiene check that judges the measured size places. New reviews leave it
/// to the size checks; a review stored earlier can still hold it.
pub(in crate::lean) const SIZE_CHECK: &str = "H005";

/// What the checks are judged against.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// The code as it stands.
    Existing,
    /// A commit, range or diff; without a result the working tree is the change.
    Change {
        base: &'a str,
        result: Option<&'a str>,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Brief<'a> {
    pub dir: &'a str,
    pub target: Target<'a>,
    pub files: &'a [PartFile],
    pub checks: &'a [Check],
    /// The measured sizes, what lies outside the part is left out; `None`
    /// when sizes were not measured.
    pub sizes: Option<&'a Report>,
}

/// A finding of the check agent under the id the confirm agent decides on.
#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    #[serde(flatten)]
    pub finding: NewFinding,
}

pub fn check_prompt(brief: &Brief<'_>) -> String {
    format!(
        prompts::template!(CHECK_AGENT_PROMPT),
        dir = brief.dir,
        read_only = tasks::READ_ONLY_REVIEW,
        files = file_list(brief.files),
        target = target_text(brief.target),
        checks = check_list(brief.checks),
        size = size_text(brief),
    )
}

/// A project command and what running it on the reviewed commit gave.
#[derive(Clone, Debug)]
pub struct CommandResult {
    pub command: String,
    pub result: CheckResult,
}

/// What a gate is told. `brief.files` are the files of the whole scope.
pub(in crate::lean) fn gate_check_prompt(
    brief: &Brief<'_>,
    commands: &[CommandResult],
    inputs: &mut TurnInputs,
) -> String {
    format!(
        prompts::template!(GATE_AGENT_PROMPT),
        dir = brief.dir,
        read_only = tasks::READ_ONLY_REVIEW,
        files = indexed_file_list(brief.files, inputs),
        target = target_text(brief.target),
        checks = check_list(brief.checks),
        commands = command_list(commands),
    )
}

/// Only a command that passed or failed has a result and need not run again.
fn command_list(commands: &[CommandResult]) -> String {
    if commands.is_empty() {
        return prompts::NO_COMMANDS.to_owned();
    }
    let has_result = |ran: &&CommandResult| {
        let status = ran.result.status;
        matches!(status, CheckStatus::Passed | CheckStatus::Failed)
    };
    let (ran, unrun): (Vec<_>, Vec<_>) = commands.iter().partition(has_result);
    let sections = [
        command_section(prompts::COMMANDS_RAN, &ran),
        command_section(prompts::COMMANDS_UNRUN, &unrun),
    ];
    let sections: Vec<String> = sections.into_iter().flatten().collect();
    sections.join("\n\n")
}

fn command_section(lead: &str, commands: &[&CommandResult]) -> Option<String> {
    if commands.is_empty() {
        return None;
    }
    let lines: Vec<String> = commands.iter().map(|ran| command_line(ran)).collect();
    let list = prompt_context::untrusted(prompts::COMMAND_RESULTS_LABEL, &lines.join("\n"));
    Some(format!("{lead}\n{list}"))
}

fn command_line(ran: &CommandResult) -> String {
    format!(
        prompts::template!(GATE_COMMAND_RESULT),
        command = ran.command,
        status = ran.result.status.name(),
        note = ran.result.note
    )
}

pub(in crate::lean) fn confirm_prompt(
    brief: &Brief<'_>,
    candidates: &[Candidate],
    inputs: &mut TurnInputs,
) -> String {
    let candidates = inputs.block(
        prompts::CANDIDATE_FINDINGS_LABEL,
        &prompt_context::markdown(&candidates),
        ReadFor::Review,
    );
    format!(
        prompts::template!(CONFIRM_AGENT_PROMPT),
        dir = brief.dir,
        read_only = tasks::READ_ONLY_REVIEW,
        files = indexed_file_list(brief.files, inputs),
        target = target_text(brief.target),
        checks = check_list(brief.checks),
        size = size_text(brief),
        candidates = candidates,
    )
}

fn file_list(files: &[PartFile]) -> String {
    let lines: Vec<String> = files.iter().map(PartFile::to_string).collect();
    lines.join("\n")
}

/// The list for an agent that can read it in pages, which it must when the
/// scope is large.
fn indexed_file_list(files: &[PartFile], inputs: &mut TurnInputs) -> String {
    let list = file_list(files);
    let indexed = inputs.offload(prompts::SCOPE_FILES_LABEL, &list, ReadFor::Reference);
    indexed.unwrap_or(list)
}

fn check_list(checks: &[Check]) -> String {
    let pairs = checks
        .iter()
        .map(|check| (check.id.clone(), check.text.clone()));
    tasks::obligations_text(&pairs.collect::<Vec<_>>())
}

fn target_text(target: Target<'_>) -> String {
    match target {
        Target::Existing => prompts::TARGET_EXISTING.to_owned(),
        Target::Change { base, result } => format!(
            prompts::template!(TARGET_CHANGE),
            base = base,
            range = tasks::review_range(base, result)
        ),
    }
}

fn size_text(brief: &Brief<'_>) -> String {
    if !brief.checks.iter().any(|check| check.id == SIZE_CHECK) {
        return String::new();
    }
    let measured = match brief.sizes {
        Some(sizes) => measured_text(brief.files, sizes),
        None => prompts::SIZES_NOT_MEASURED.to_owned(),
    };
    format!(prompts::template!(SIZE_CHECK_RULES), measured = measured)
}

fn measured_text(files: &[PartFile], sizes: &Report) -> String {
    let inside = |place: &&Place| {
        let mut files = files.iter();
        files.any(|file| file.covers(&place.path, place.line, place.line))
    };
    let places = sizes.places.iter().filter(inside);
    let measured: Vec<String> = places.map(Place::describe).collect();
    let list = if measured.is_empty() {
        prompts::NO_SIZE_PLACES.to_owned()
    } else {
        measured.join("\n")
    };
    let text = format!(prompts::template!(SIZE_PLACES), places = list);
    let in_part = |unread: &&Unmeasured| files.iter().any(|file| file.path == unread.path);
    match code_size::unmeasured_text(sizes.unmeasured.iter().filter(in_part)) {
        Some(unread) => format!("{text}\n{unread}"),
        None => text,
    }
}
