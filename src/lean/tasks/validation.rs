use super::*;
use crate::lean::prompts;
use crate::lean::store::Task;

/// The id of the obligation to meet the task's own goal.
pub const GOAL_CHECK: &str = "goal";

/// Stable ids for the runtime-owned hygiene obligations. These ids are
/// reserved in authored acceptance criteria so a verdict cannot have two
/// different obligations under one coverage key.
pub const HYGIENE_OBLIGATION_IDS: [&str; 4] = ["H001", "H002", "H003", "H004"];

const HYGIENE_EVIDENCE_RULE: &str = "Evidence contract: every H status (ok, issue, blocked, or n/a) needs a nonempty evidence-backed note/citation to the runtime bundle and an exact review-input ID, or the bundle ID with a diff/range, file:line/path; an ordinary evidence ID, agent_evidence, or task.feedback is not authoritative; missing, unreadable, or stale evidence is `blocked`. A violation needs status `issue` and an H-linked blocking finding with file/location that prevents approval.";

const HYGIENE_OBLIGATION_TEXT: [(&str, &str); 4] = [
    (
        "H001",
        "minimal imports: inspect the actual imports/diff, not just the worker's report; flag unnecessary fully qualified imports and allow one only for a real naming conflict or ambiguity; preserving existing style and avoiding unrelated import rewrites do not excuse a style-only qualified import",
    ),
    (
        "H002",
        "clean whitespace: inspect added/changed text lines for spaces/tabs on otherwise empty lines and trailing spaces/tabs; exclude binary files and unrelated pre-existing violations",
    ),
    (
        "H003",
        "cleanup: remove task-created scratch/helper artifacts (one-off scripts, temporary files, logs, caches) from both the delivered commit and the worker worktree; preserve intentional source, tests, fixtures, declared outputs, required project files, and user/baseline files",
    ),
    (
        "H004",
        "clarity/comments: new implementation code must be self-explanatory and must not depend on comments; do not add or require explanatory comments, and do not delete unrelated existing comments",
    ),
];

/// Whether an id belongs to the runtime-owned hygiene set.
pub fn is_hygiene_obligation_id(id: &str) -> bool {
    HYGIENE_OBLIGATION_IDS.contains(&id)
}

/// What a task's reviewer must account for in its verdict, with ids: the
/// task's goal (`goal`), each acceptance criterion assigned to it (by its
/// task-local id) and its kind's share of the risk catalog (`R001`…). This is
/// the authored compatibility bridge: it deliberately does not add runtime
/// hygiene checks. Use [`task_review_obligations`] for an applicable
/// independent task-review turn.
pub fn obligations(task: &TaskContract) -> Vec<(String, String)> {
    std::iter::once((
        GOAL_CHECK.to_owned(),
        format!(prompts::template!(OBLIGATIONS), task.goal),
    ))
    .chain(
        task.acceptance_criteria
            .iter()
            .map(|criterion| (criterion.id.clone(), criterion.text.clone())),
    )
    .chain(crate::lean::risks::for_task(task))
    .collect()
}

/// Whether this is the independent task-reviewer turn that owes the scoped
/// hygiene checks. Other review roles, options-related work, report-only
/// reviews, integration batches, and non-code tasks retain authored
/// obligations only.
pub fn task_review_applies(task: &TaskContract, role: &str) -> bool {
    task_review_applies_inner(task, role, None)
}

/// The runtime role uses the database task UUID, while a contract's authored
/// id is its human-facing id. Accept the exact runtime binding as well as the
/// contract-only form used by focused obligation tests.
pub fn task_review_applies_for_task(task: &Task, spec: &TaskContract, role: &str) -> bool {
    task_review_applies_inner(spec, role, Some(task.id.as_str()))
}

/// Whether a task is options-related: an Options task, a task owned by an
/// options task, or a task depending on an options prerequisite. Mirrors the
/// options exemptions in [`task_review_applies_inner`].
pub fn is_options_related(task: &TaskContract) -> bool {
    task.kind == WorkKind::Options
        || task.options_for.is_some()
        || worker::has_options_prerequisite(task)
}

fn task_review_applies_inner(task: &TaskContract, role: &str, database_id: Option<&str>) -> bool {
    let authored = role.strip_prefix("reviewer:") == Some(task.id.as_str());
    let runtime = database_id
        .and_then(|id| role.strip_prefix("reviewer:").map(|role| role == id))
        .unwrap_or(false);
    (authored || runtime)
        && !task.integration_batch
        && !is_report_only_review_task(task)
        && task.changes_code()
        && task.kind != WorkKind::Options
        && task.options_for.is_none()
        && !worker::has_options_prerequisite(task)
}

/// The four runtime-owned checks, with the same evidence rule used by the
/// obligation and MCP-schema paths.
pub fn hygiene_obligations() -> Vec<(String, String)> {
    HYGIENE_OBLIGATION_TEXT
        .iter()
        .map(|(id, text)| ((*id).to_owned(), format!("{text}. {HYGIENE_EVIDENCE_RULE}")))
        .collect()
}

pub fn hygiene_obligations_text() -> String {
    obligations_text(&hygiene_obligations())
}

/// Obligations for a task-review turn. Authored goal, criteria, and risks keep
/// their existing order; applicable independent code reviews append exactly
/// H001–H004. A legacy authored collision is an error instead of being renamed
/// or silently overwritten in the verdict's coverage map.
pub fn task_review_obligations(task: &TaskContract, role: &str) -> Result<Vec<(String, String)>> {
    task_review_obligations_inner(task, role, None)
}

/// Obligations for a task-review turn when the runtime already knows, from
/// the database task, that a hygiene bundle was captured for this reviewer.
/// This is the contract-only form of [`task_review_obligations_for_task`]
/// used by the MCP schema, whose state carries a contract but not a database
/// task: `captured` is that applicability decision, and it never widens it
/// to options, report-only, plan, plain, non-code or integration reviews.
pub fn task_review_obligations_with_captured_hygiene(
    task: &TaskContract,
    captured: bool,
) -> Result<Vec<(String, String)>> {
    reject_reserved_hygiene_collisions(task)?;
    let mut result = obligations(task);
    if captured {
        result.extend(hygiene_obligations());
    }
    Ok(result)
}

pub fn task_review_obligations_for_task(
    task: &Task,
    spec: &TaskContract,
    role: &str,
) -> Result<Vec<(String, String)>> {
    task_review_obligations_inner(spec, role, Some(task.id.as_str()))
}

/// The obligations actually rendered for a task-review turn. H checks are
/// added only after a result exists and the reviewer prompt has a runtime
/// bundle to cite; early/legacy turns retain the authored contract.
pub fn task_review_obligations_for_turn(
    task: &Task,
    spec: &TaskContract,
    role: &str,
) -> Result<Vec<(String, String)>> {
    let obligations = task_review_obligations_for_task(task, spec, role)?;
    if task.round > 0 && task.result.is_some() {
        return Ok(obligations);
    }
    Ok(obligations
        .into_iter()
        .filter(|(id, _)| !is_hygiene_obligation_id(id))
        .collect())
}

fn task_review_obligations_inner(
    task: &TaskContract,
    role: &str,
    database_id: Option<&str>,
) -> Result<Vec<(String, String)>> {
    reject_reserved_hygiene_collisions(task)?;
    let mut result = obligations(task);
    if task_review_applies_inner(task, role, database_id) {
        // Keep the evidence rule in each returned text so the obligation is
        // self-contained rather than relying on a prompt or schema change.
        result.extend(hygiene_obligations());
    }
    Ok(result)
}

fn reject_reserved_hygiene_collisions(task: &TaskContract) -> Result<()> {
    if let Some(criterion) = task
        .acceptance_criteria
        .iter()
        .find(|criterion| is_hygiene_obligation_id(&criterion.id))
    {
        return Err(Error::Invalid(format!(
            "task {}: acceptance criterion {} collides with reserved hygiene obligation {}; contract revision is required, so this review is blocked",
            task.id, criterion.id, criterion.id
        )));
    }
    Ok(())
}

/// How the catalog risks bind: as failures to rule out for this task's goal,
/// not as deliverables.
pub(super) fn risks_note(_task: &TaskContract) -> String {
    prompts::RISK_CATALOG_RULES.to_owned()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn contract(id: &str, kind: &str, depends_on: &[&str]) -> TaskContract {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": "t", "goal": "g", "kind": kind,
            "change_kind": "code",
            "acceptance_criteria": [],
            "depends_on": depends_on,
            "reviewer": {"summary": "r"}
        }))
        .unwrap()
    }

    #[test]
    fn options_related_covers_prerequisite_dependencies() {
        assert!(is_options_related(&contract(
            "impl",
            "implementation",
            &["impl-options"]
        )));
        assert!(is_options_related(&contract(
            "impl",
            "implementation",
            &["impl-options-2"]
        )));
        assert!(is_options_related(&contract("opts", "options", &[])));
        assert!(!is_options_related(&contract(
            "plain",
            "implementation",
            &["other"]
        )));
    }
}
