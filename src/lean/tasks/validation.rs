use super::*;
use crate::lean::prompts;

/// The id of the obligation to meet the task's own goal.
pub const GOAL_CHECK: &str = "goal";

/// What a task's reviewer must account for in its verdict, with ids: the
/// task's goal (`goal`), each acceptance criterion assigned to it (by its
/// task-local id) and its kind's share of the risk catalog (`R001`…). Nothing
/// else: no generated risks and no checks the runtime adds on its own.
pub fn obligations(task: &TaskContract) -> Vec<(String, String)> {
    let mut presented = task.clone();
    normalize_options_presentation(&mut presented);
    std::iter::once((
        GOAL_CHECK.to_owned(),
        format!(prompts::template!(OBLIGATIONS), presented.goal),
    ))
    .chain(
        task.acceptance_criteria
            .iter()
            .map(|criterion| (criterion.id.clone(), criterion.text.clone())),
    )
    .chain(crate::lean::risks::for_kind(task.kind))
    .collect()
}

/// How the catalog risks bind: as failures to rule out for this task's goal,
/// not as deliverables. Read literally, a context task's thirty risks ask for
/// every graph, matrix and map in the project, and its rounds never end.
pub(super) fn risks_note(task: &TaskContract) -> String {
    let mut note = prompts::RISK_CATALOG_RULES.to_owned();
    if task.kind == crate::config::WorkKind::Context {
        note.push_str(prompts::CONTEXT_RISK_RULES);
    }
    note
}

pub(super) fn obligations_text(obligations: &[(String, String)]) -> String {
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
/// rejects it, and its note reaches the worker as a finding. For a read-only
/// task (`read_only`) an `issue` on a risk (`R…`) describes the state of the
/// code the report analyses, which the worker cannot change; it stays in the
/// verdict's coverage and does not reject the report.
pub fn settle(verdict: &mut Verdict, obligations: &[(String, String)], read_only: bool) {
    let missing = unaccounted(verdict, obligations);
    append_missing_finding(verdict, &missing);
    append_unsettled_findings(verdict, obligations, read_only);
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

fn append_unsettled_findings(
    verdict: &mut Verdict,
    obligations: &[(String, String)],
    _read_only: bool,
) {
    for (id, text) in obligations {
        append_unsettled_finding(verdict, id, text);
    }
}

fn append_unsettled_finding(verdict: &mut Verdict, id: &str, text: &str) {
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
    if has_severe_check_finding(verdict, id) {
        return;
    }
    verdict.findings.push(serde_json::json!({
        "id": format!("check:{id}"), "check": id, "severity": "medium",
        "issue": format!("{unsettled}{text}: {}", entry["note"].as_str().unwrap_or_default()),
        "where": id,
    }));
}

fn has_severe_check_finding(verdict: &Verdict, id: &str) -> bool {
    verdict.findings.iter().any(|finding| {
        finding["check"] == id
            && matches!(
                finding["severity"].as_str(),
                Some("critical" | "high" | "medium")
            )
    })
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
