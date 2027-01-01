//! What a check agent and a confirm agent are told. Prompts name files and
//! line ranges; the agents read the contents in their checkout.

use super::security::tools_text;
use super::{Check, CheckResult, CheckStatus, PartFile, Source};
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::code_size::{self, Place, Report, Unmeasured};
use crate::lean::{build_turn, prompt_context, prompts, tasks};

mod confirm;
mod summary;
#[cfg(test)]
mod tests;

pub(in crate::lean) use confirm::{Candidate, confirm_prompt};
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
    /// Whether findings of low severity are wanted.
    pub trifles: bool,
    /// The project's own commands with what they gave on the reviewed commit;
    /// `None` when that is not known.
    pub commands: Option<&'a [CommandResult]>,
}

/// For a reviewer, who reads where all the others read.
fn reading_rules(brief: &Brief<'_>) -> String {
    format!(
        prompts::template!(READING_REVIEW),
        commands = command_text(brief),
        TEMPORARY = prompts::REVIEW_TEMPORARY
    )
}

/// For an agent that may try things in the checkout it works in.
fn trying_rules(brief: &Brief<'_>) -> String {
    format!(
        prompts::template!(TRYING_REVIEW),
        commands = command_text(brief),
        BUILD_TURN = build_rules(),
        TEMPORARY = prompts::REVIEW_TEMPORARY
    )
}

fn build_rules() -> String {
    format!(
        prompts::template!(BUILD_TURN),
        build = build_turn::prefix(),
        minutes = build_turn::REVIEW_LIMIT.as_secs() / 60
    )
}

/// `reads_on` is for a reviewer that has just judged the same files by other
/// checks and still has that conversation.
pub fn check_prompt(brief: &Brief<'_>, reads_on: bool) -> String {
    let read_only = reading_rules(brief);
    let (files, target) = (file_list(brief.files), target_text(brief.target));
    let (checks, size) = (check_list(brief.checks), size_text(brief));
    let trifles = no_trifles(brief);
    if reads_on {
        return format!(
            prompts::template!(CHECK_AGENT_NEXT_PROMPT),
            dir = brief.dir,
            read_only = read_only,
            files = files,
            target = target,
            checks = checks,
            size = size,
            FINDING_RULES = prompts::FINDING_RULES,
            trifles = trifles,
        );
    }
    format!(
        prompts::template!(CHECK_AGENT_PROMPT),
        dir = brief.dir,
        read_only = read_only,
        files = files,
        target = target,
        checks = checks,
        size = size,
        FINDING_RULES = prompts::FINDING_RULES,
        trifles = trifles,
    )
}

fn no_trifles(brief: &Brief<'_>) -> &'static str {
    match brief.trifles {
        true => "",
        false => prompts::FINDING_NO_TRIFLES,
    }
}

/// A project command and what running it on the reviewed commit gave.
#[derive(Clone, Debug)]
pub struct CommandResult {
    pub command: String,
    pub result: CheckResult,
}

/// What a gate is told. `brief.files` are the files of the whole scope.
pub(in crate::lean) fn gate_check_prompt(brief: &Brief<'_>, inputs: &mut TurnInputs) -> String {
    format!(
        prompts::template!(GATE_AGENT_PROMPT),
        dir = brief.dir,
        read_only = trying_rules(brief),
        files = indexed_file_list(brief.files, inputs),
        target = target_text(brief.target),
        checks = check_list(brief.checks),
        tools = dependency_text(brief).unwrap_or_default(),
        FINDING_RULES = prompts::FINDING_RULES,
        trifles = no_trifles(brief),
    )
}

/// How to ask what is behind and what is unsafe; `None` for checks that are not
/// about dependencies.
fn dependency_text(brief: &Brief<'_>) -> Option<String> {
    let mut checks = brief.checks.iter();
    let asked = checks.any(|check| check.source == Source::Dependency);
    let paths = brief.files.iter().map(|file| file.path.as_str());
    asked.then(|| {
        format!(
            prompts::template!(DEPENDENCY_TOOLS),
            tools = tools_text(paths)
        )
    })
}

fn command_text(brief: &Brief<'_>) -> String {
    let unknown = || prompts::NO_COMMAND_RESULTS.to_owned();
    brief.commands.map_or_else(unknown, command_list)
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
