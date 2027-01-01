//! What the agent is told that tests the findings of a check agent.

use super::{
    Brief, check_list, dependency_text, indexed_file_list, size_text, target_text, trying_rules,
};
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::code_review::{FindingState, NewFinding, finding_label, place_text};
use crate::lean::store::ReviewFinding;
use crate::lean::{prompt_context, prompts};
use serde::Serialize;

/// A finding of the check agent under the id the confirm agent decides on.
#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    #[serde(flatten)]
    pub finding: NewFinding,
}

/// `known` are the findings that other agents reported in the same files.
pub(in crate::lean) fn confirm_prompt(
    brief: &Brief<'_>,
    candidates: &[Candidate],
    known: &[ReviewFinding],
    inputs: &mut TurnInputs,
) -> String {
    let may_repeat = candidates.len() > 1 || !known.is_empty();
    let candidates = inputs.block(
        prompts::CANDIDATE_FINDINGS_LABEL,
        &prompt_context::markdown(&candidates),
        ReadFor::Review,
    );
    let known = may_repeat.then(|| known_text(known, inputs));
    format!(
        prompts::template!(CONFIRM_AGENT_PROMPT),
        dir = brief.dir,
        read_only = trying_rules(brief),
        files = indexed_file_list(brief.files, inputs),
        target = target_text(brief.target),
        checks = check_list(brief.checks),
        size = dependency_text(brief).unwrap_or_else(|| size_text(brief)),
        candidates = candidates,
        known = known.unwrap_or_default(),
        trifles = match brief.trifles {
            true => "",
            false => prompts::CONFIRM_NO_TRIFLES,
        },
    )
}

fn known_text(known: &[ReviewFinding], inputs: &mut TurnInputs) -> String {
    let lines: Vec<String> = known.iter().map(known_line).collect();
    let list = lines.join("\n");
    let findings = match known {
        [] => String::new(),
        _ => inputs.block(prompts::KNOWN_FINDINGS_LABEL, &list, ReadFor::Review),
    };
    format!(prompts::template!(KNOWN_FINDINGS), findings = findings)
}

fn known_line(finding: &ReviewFinding) -> String {
    let state = match finding.state {
        FindingState::Candidate => "not decided yet",
        FindingState::NotChecked => "could not be tested",
        _ => "confirmed",
    };
    let path = finding.path.as_deref().unwrap_or_default();
    format!(
        prompts::template!(KNOWN_FINDING),
        label = finding_label(finding.number),
        severity = finding.severity.name(),
        state = state,
        place = place_text(path, finding.line),
        problem = finding.problem
    )
}
