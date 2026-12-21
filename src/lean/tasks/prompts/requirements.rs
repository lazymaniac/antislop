use super::*;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::prompts;

pub(crate) const READ_ONLY_REVIEW: &str = prompts::READ_ONLY_REVIEW;

/// Task-reviewer rules matching `schema::review()` (`reproduction`,
/// `carry_findings`, `resolution_evidence`).
pub(super) const TASK_REVIEW_RULES: &str = prompts::TASK_REVIEW_RULES;

pub(super) const COVERAGE_FORMAT: &str = prompts::COVERAGE_FORMAT;

/// What identifies a set of findings across rounds: severity, place and the
/// first sentence of each issue, so rewording of the notes does not hide a
/// repeat.
pub fn findings_key(findings: &[Value]) -> String {
    findings
        .iter()
        .map(|finding| match finding {
            Value::String(text) => first_sentence(text),
            other => format!(
                "{}|{}|{}",
                other["severity"].as_str().unwrap_or("?"),
                other["where"].as_str().unwrap_or_default(),
                first_sentence(other["issue"].as_str().unwrap_or_default())
            ),
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("\n")
}

fn first_sentence(text: &str) -> String {
    let end = text
        .find([';', ':'])
        .or_else(|| text.find(". "))
        .unwrap_or(text.len());
    text[..end].trim().to_lowercase()
}

pub fn findings_text(findings: &[Value]) -> String {
    findings
        .iter()
        .map(|finding| match finding {
            Value::String(text) => {
                format!(crate::lean::prompts::template!(PLAIN_FINDING), text = text)
            }
            other => {
                let severity = other["severity"].as_str().filter(|s| !s.is_empty());
                let location = other["where"].as_str().filter(|s| !s.is_empty());
                let reproduction = other["reproduction"]["evidence"]
                    .as_str()
                    .filter(|evidence| !evidence.is_empty())
                    .map(|evidence| {
                        format!(
                            crate::lean::prompts::template!(FINDING_REPRODUCTION),
                            scenario = other["reproduction"]["scenario"]
                                .as_str()
                                .unwrap_or_default(),
                            evidence = evidence
                        )
                    })
                    .unwrap_or_default();
                format!(
                    crate::lean::prompts::template!(FINDING),
                    other["id"]
                        .as_str()
                        .map(|id| format!(crate::lean::prompts::template!(FINDING_ID), id = id))
                        .unwrap_or_default(),
                    severity
                        .map(|s| format!(crate::lean::prompts::template!(FINDING_SEVERITY), s = s))
                        .unwrap_or_default(),
                    other["issue"].as_str().unwrap_or_default(),
                    location
                        .map(|s| format!(crate::lean::prompts::template!(FINDING_LOCATION), s = s))
                        .unwrap_or_default(),
                ) + &reproduction
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a fresh session of a later round adds to its base prompt, which
/// already carries the task and its dependency data: only the non-empty
/// facts of earlier rounds, each field skipped when it says nothing. A
/// clean first round produces no handoff at all, so the `Continuation`
/// section is omitted entirely.
pub(crate) fn round_handoff_prompt(
    handoff: &crate::lean::rounds::RoundHandoff,
    reviewer: bool,
    inputs: &mut TurnInputs,
) -> String {
    let mut blocks = vec![format!(
        prompts::template!(ROUND_HANDOFF_HEADER),
        handoff.round
    )];
    if handoff.interrupted {
        blocks.push(prompts::template!(ROUND_HANDOFF_INTERRUPTED).into());
    }
    if let Some((round, _)) = &handoff.report {
        blocks.push(format!(
            prompts::template!(PREVIOUS_WORKER_REPORT),
            round = round
        ));
    }
    if let Some(findings) = handoff_findings(handoff, reviewer, inputs) {
        blocks.push(format!(
            prompts::template!(ROUND_HANDOFF_FINDINGS),
            findings
        ));
    }
    let commits: Vec<String> = [
        handoff.base.as_deref().map(|base| format!("base {base}")),
        handoff
            .result
            .as_deref()
            .map(|result| format!("latest result {result}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !commits.is_empty() {
        blocks.push(format!(
            prompts::template!(ROUND_HANDOFF_COMMITS),
            commits.join(", ")
        ));
    }
    if !handoff.files.is_empty() {
        blocks.push(format!(
            prompts::template!(ROUND_HANDOFF_FILES),
            handoff.files.join(", ")
        ));
    }
    if handoff.change_kind.has_delivery() && (handoff.round > 1 || handoff.result.is_some()) {
        blocks.push(prompts::template!(ROUND_HANDOFF_INSPECT).into());
    }
    if !handoff.interruptions.is_empty() {
        blocks.push(format!(
            prompts::template!(ROUND_HANDOFF_INTERRUPTIONS),
            crate::lean::prompt_context::markdown(&handoff.interruptions)
        ));
    }
    if !handoff.comments.is_empty() {
        blocks.push(format!(
            prompts::template!(ROUND_HANDOFF_COMMENTS),
            crate::lean::prompt_context::untrusted(
                prompts::OPEN_COMMENTS_LABEL,
                &crate::lean::prompt_context::markdown(&handoff.comments)
            )
        ));
    }
    let protection = handoff_protection(handoff);
    if !protection.is_empty() {
        blocks.push(protection);
    }
    if blocks.len() == 1 {
        // A clean first round carries no handoff at all.
        return String::new();
    }
    blocks.join("\n")
}

/// Findings only exist when a reviewer left at least one; the worker gets
/// them as a required reference block, the reviewer a pointer to the verdict.
fn handoff_findings(
    handoff: &crate::lean::rounds::RoundHandoff,
    reviewer: bool,
    inputs: &mut TurnInputs,
) -> Option<String> {
    let items = handoff
        .verdict
        .as_ref()
        .and_then(|v| v["findings"].as_array())
        .filter(|items| !items.is_empty())?;
    Some(if reviewer {
        prompts::PREVIOUS_REVIEW_FINDINGS.into()
    } else {
        inputs.block(
            prompts::UNRESOLVED_FINDINGS_LABEL,
            &findings_text(items),
            ReadFor::Reference,
        )
    })
}

fn handoff_protection(handoff: &crate::lean::rounds::RoundHandoff) -> String {
    if handoff.protected_paths.is_empty() {
        return String::new();
    }
    format!(
        prompts::template!(HANDOFF_PROTECTION),
        handoff.primary.display(),
        handoff.protected_paths.join(", ")
    )
}
