mod hygiene;

use super::*;
use crate::lean::prompts;
pub use hygiene::*;
use std::borrow::Borrow;
use std::collections::HashSet;

/// The id of the obligation to meet the task's own goal.
pub const GOAL_CHECK: &str = "goal";

/// What a task's own reviewer accounts for, as its prompt lists it, with the
/// rule for judging code quality where checks of code are among it.
pub(super) fn review_checks_text(
    task: &TaskContract,
    selected_risks: &[(String, String)],
) -> String {
    let obligations = obligations_text(&obligations_for(task, selected_risks));
    let judges_code =
        |(id, _): &(String, String)| is_hygiene_obligation_id(id) && id != CONTEXT_CHECK;
    if selected_risks.iter().any(judges_code) {
        format!("{obligations}\n{}", prompts::QUALITY_CHECK_RULES)
    } else {
        obligations
    }
}

/// What a task's reviewer must account for in its verdict, with ids: the
/// task's goal (`goal`), each acceptance criterion assigned to it (by its
/// task-local id) and the checks selected for it (`R001`…, `H001`…).
pub fn obligations_for<I>(task: &TaskContract, selected_risks: I) -> Vec<(String, String)>
where
    I: IntoIterator,
    I::Item: std::borrow::Borrow<(String, String)>,
{
    std::iter::once((
        GOAL_CHECK.to_owned(),
        format!(prompts::template!(OBLIGATIONS), task.goal),
    ))
    .chain(
        task.acceptance_criteria
            .iter()
            .map(|criterion| (criterion.id.clone(), criterion.text.clone())),
    )
    .chain(selected_risks.into_iter().map(|risk| {
        let (id, text) = risk.borrow();
        (id.clone(), text.clone())
    }))
    .collect()
}

/// How the catalog risks bind: as failures to rule out for this task's goal,
/// not as deliverables.
pub(super) fn risks_note(_task: &TaskContract) -> String {
    prompts::RISK_CATALOG_RULES.to_owned()
}

pub(in crate::lean) fn obligations_text(obligations: &[(String, String)]) -> String {
    obligations
        .iter()
        .map(|(id, text)| format!(prompts::template!(OBLIGATIONS_TEXT), id = id, text = text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The obligations a verdict does not account for: missing, with another
/// status than ok, issue, blocked or n/a, or without a note on what was
/// checked or why it does not apply. One reading with the card's counters.
pub fn unaccounted<'a>(
    verdict: &Verdict,
    obligations: &'a [(String, String)],
) -> Vec<&'a (String, String)> {
    obligations
        .iter()
        .filter(|(id, _)| {
            let entry = verdict
                .coverage
                .get(id.as_str())
                .cloned()
                .unwrap_or_default();
            counted_status(&entry) == "missing"
        })
        .collect()
}

/// A verdict counts only with every obligation accounted for; one marked
/// `issue` or `blocked` (it could not be settled; missing data is not `ok`)
/// rejects it, and its note reaches the worker as a finding.
/// Returns the obligations the reviewer's verdict did not account for.
pub fn settle<'a>(
    verdict: &mut Verdict,
    obligations: &'a [(String, String)],
) -> Vec<&'a (String, String)> {
    let missing = unaccounted(verdict, obligations);
    append_missing_finding(verdict, &missing);
    append_unsettled_findings(verdict, obligations);
    missing
}

fn append_missing_finding(verdict: &mut Verdict, missing: &[&(String, String)]) {
    if missing.is_empty() {
        return;
    }
    verdict.approved = false;
    verdict.findings.push(serde_json::json!({
        "severity": "high",
        "issue": format!(
            "the reviewer's verdict does not account for {}",
            missing
                .iter()
                .map(|(id, text)| format!("{id} ({text})"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        "where": "verdict",
    }));
}

fn append_unsettled_findings(verdict: &mut Verdict, obligations: &[(String, String)]) {
    let mut severe = severe_checks(&verdict.findings);
    for (id, text) in obligations {
        append_unsettled_finding(verdict, &mut severe, id, text);
    }
}

fn append_unsettled_finding(
    verdict: &mut Verdict,
    severe: &mut HashSet<String>,
    id: &str,
    text: &str,
) {
    let entry = verdict.coverage.get(id).cloned().unwrap_or_default();
    let unsettled = match entry["status"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("issue") => "",
        Some("blocked") => "could not be settled: ",
        _ => return,
    };
    verdict.approved = false;
    // The finding added here is severe too, so a repeated id adds only one.
    if !severe.insert(id.to_owned()) {
        return;
    }
    verdict.findings.push(serde_json::json!({
        "id": format!("check:{id}"), "check": id, "severity": "medium",
        "issue": format!("{unsettled}{text}: {}", entry["note"].as_str().unwrap_or_default()),
        "where": id,
    }));
}

/// The checks that already have a blocking finding.
fn severe_checks(findings: &[serde_json::Value]) -> HashSet<String> {
    findings
        .iter()
        .filter(|finding| crate::lean::progress::blocks(finding))
        .filter_map(|finding| finding["check"].as_str().map(str::to_owned))
        .collect()
}

/// One progress line of a reviewer: it started on an obligation (`status`
/// is `None`) or settled it.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckUpdate {
    pub id: String,
    pub status: Option<String>,
    pub note: String,
}

/// The user's comments on checks, for the reviewer: an untrusted block the
/// reviewer answers inside each check's note.
pub fn check_comments_text(comments: &[(String, String)]) -> String {
    if comments.is_empty() {
        return String::new();
    }
    let list: Vec<String> = comments
        .iter()
        .map(|(id, text)| format!(prompts::template!(CHECK_COMMENT), id = id, text = text))
        .collect();
    format!(
        prompts::template!(CHECK_COMMENTS),
        crate::lean::prompt_context::untrusted("User check comments", &list.join("\n"))
    )
}
