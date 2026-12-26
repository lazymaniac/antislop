use super::*;
use crate::lean::prompts;
use std::borrow::Borrow;
use std::collections::HashSet;

/// The id of the obligation to meet the task's own goal.
pub const GOAL_CHECK: &str = "goal";

/// Stable ids for the hygiene obligations appended to independent code
/// reviews. Reserved in authored acceptance criteria so a verdict cannot
/// have two different obligations under one coverage key. H002 is retired:
/// the runtime measures whitespace itself.
pub const HYGIENE_OBLIGATION_IDS: [&str; 9] = [
    "H001", "H003", "H004", "H005", "H006", "H007", "H008", "H009", "H010",
];

const HYGIENE_OBLIGATION_TEXT: [(&str, &str); 9] = [
    (
        "H001",
        "Minimal imports: inspect the actual imports and diff, not just the worker's report; flag an unnecessary fully qualified import and allow one only for a genuine naming conflict or ambiguity; preserving existing style and avoiding unrelated import rewrites do not excuse a style-only qualified import",
    ),
    (
        "H003",
        "Cleanup: remove task-created scratch, helper, temporary, log and cache artifacts from both the delivered commit and the worker checkout; preserve intentional source, tests, fixtures, declared outputs, required project files, and user or baseline files",
    ),
    (
        "H004",
        "Comments: new code must be clear without them. Flag a new comment that says what the code does. Allow a short one that says why the code is unusual: an outside constraint, a workaround, an order that matters. Documentation the project requires is no violation, and unrelated existing comments stay",
    ),
    (
        "H005",
        "Size: the runtime measured this change and its result is given with the changes; do not count again. For each place it lists as over a limit, judge the worker's reason: it is an issue when there is no reason or when a split would make the code clearer. Also flag a function cut into pieces that have no purpose of their own, or lines squeezed together to pass. Without a measurement, only check the added lines of source for spaces or tabs at the end",
    ),
    (
        "H006",
        "Reuse: a new function, type, constant or rule must not repeat one that exists in the repository or elsewhere in this change. Search for it by behavior as well as by name, and say in the note what you searched for. The same rule in two places is an issue; code that only looks alike is not",
    ),
    (
        "H007",
        "Structure: each new or changed function does one thing at one level of detail. Logic stays apart from storage, network and screen code where the rest of the project keeps them apart",
    ),
    (
        "H008",
        "Hard to misuse: invalid state is ruled out by a type or checked on entry, and only what others need is visible outside. Several adjacent boolean parameters, or calls that work only in an order nothing enforces, are an issue",
    ),
    (
        "H009",
        "Simplicity: no abstraction with a single hypothetical use, no unreachable path, no old version left beside the new one, and no clearly shorter solution with the same behavior",
    ),
    (
        "H010",
        "Readability: names say what the code does in the project's own terms. Layout and error handling follow the neighbouring code; when flagging a departure, name the existing pattern",
    ),
];

/// Whether an id belongs to the hygiene set.
pub fn is_hygiene_obligation_id(id: &str) -> bool {
    HYGIENE_OBLIGATION_IDS.contains(&id)
}

/// The hygiene obligations, in stable order.
pub fn hygiene_obligations() -> Vec<(String, String)> {
    HYGIENE_OBLIGATION_TEXT
        .iter()
        .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
        .collect()
}

/// Whether this is an independent task review that owes the hygiene checks:
/// a `reviewer:` turn for a code-changing task that is not an Options task,
/// an Options owner, an Options-prerequisite dependent, a report-only
/// review, or an integration batch. Other review roles (plain `code-review`,
/// `auditor`, `plan-reviewer`) keep the authored list.
pub fn task_review_applies(task: &TaskContract, role: &str) -> bool {
    role.strip_prefix("reviewer:").is_some()
        && !task.integration_batch
        && !is_report_only_review_task(task)
        && task.changes_code()
        && task.kind != WorkKind::Options
        && task.options_for.is_none()
        && !super::worker::has_options_prerequisite(task)
}

/// Obligations for a task-review turn: the authored goal, criteria and
/// risks in their existing order, plus the hygiene checks when the review
/// applies. An authored criterion colliding with a reserved H id is an
/// error rather than a silent rename or overwrite.
pub fn task_review_obligations(
    task: &TaskContract,
    role: &str,
    selected_risks: &[(String, String)],
) -> crate::Result<Vec<(String, String)>> {
    if let Some(criterion) = task
        .acceptance_criteria
        .iter()
        .find(|criterion| is_hygiene_obligation_id(&criterion.id))
    {
        return Err(crate::Error::Invalid(format!(
            "task {}: acceptance criterion {} collides with reserved hygiene obligation {}",
            task.id, criterion.id, criterion.id
        )));
    }
    let mut result = obligations_for(task, selected_risks);
    if task_review_applies(task, role) {
        result.extend(hygiene_obligations());
    }
    Ok(result)
}

/// Obligations of the task's own reviewer; without the hygiene checks for a
/// reserved-id collision, which plan validation rejects.
pub fn review_obligations(
    task: &TaskContract,
    selected_risks: &[(String, String)],
) -> Vec<(String, String)> {
    task_review_obligations(task, &format!("reviewer:{}", task.id), selected_risks)
        .unwrap_or_else(|_| obligations_for(task, selected_risks))
}

/// The obligations of a task's own reviewer as its prompt lists them, with the
/// rule for judging code quality where the hygiene checks apply.
pub(super) fn review_checks_text(
    task: &TaskContract,
    selected_risks: &[(String, String)],
) -> String {
    let obligations = obligations_text(&review_obligations(task, selected_risks));
    if task_review_applies(task, &format!("reviewer:{}", task.id)) {
        format!("{obligations}\n{}", prompts::QUALITY_CHECK_RULES)
    } else {
        obligations
    }
}

/// What a task's reviewer must account for in its verdict, with ids: the
/// task's goal (`goal`), each acceptance criterion assigned to it (by its
/// task-local id) and its kind's share of the risk catalog (`R001`…). Nothing
/// else: no generated risks and no checks the runtime adds on its own.
/// Compose the goal, authored criteria, and an explicitly selected risk list.
/// Callers own selection: the pinned generation selection for task reviews,
/// the effective project catalog for fresh previews and independent
/// requests, and the named shipped defaults only for legacy interpretation.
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
