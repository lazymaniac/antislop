//! The fix of marked findings: its confirmed scope and what every plan of it
//! must hold.

use super::{FindingState, Freshness, UPGRADE_CHECKS, finding_label, place_text};
use crate::lean::prompt_context::{markdown, untrusted};
use crate::lean::prompts;
use crate::lean::store::{FindingDetail, ReviewFinding};
use crate::lean::tasks::TaskContract;
use serde_json::json;
use std::collections::BTreeSet;

/// What the session is asked and what is confirmed for it.
pub struct FixScope {
    /// The user's request, which names the findings to fix.
    pub request: String,
    pub summary: String,
}

/// The scope of a fix of the previewed findings, which starts from the branch
/// `start`. Those whose code is not there are only named.
pub fn confirmed_fix(findings: &[(FindingDetail, Freshness)], start: &str) -> FixScope {
    let (taken, left): (Vec<_>, Vec<_>) = findings.iter().partition(|(_, at)| at.fixable());
    let taken_labels = labels(taken.iter().map(|(detail, _)| detail.finding.number));
    let request = format!(prompts::template!(FIX_REQUEST), findings = taken_labels);
    let entries: Vec<String> = taken.iter().map(|(found, at)| entry(found, *at)).collect();
    let mut summary = format!(
        prompts::template!(FIX_SCOPE),
        request = request,
        findings = entries.join("\n\n")
    );
    let upgrades = taken.iter().map(|(detail, _)| &detail.finding);
    let upgrades = upgrades.filter(|finding| UPGRADE_CHECKS.contains(&&*finding.check));
    let upgrades = labels(upgrades.map(|finding| finding.number));
    if !upgrades.is_empty() {
        summary.push_str(&format!(
            prompts::template!(FIX_UPGRADES),
            findings = upgrades
        ));
    }
    if !left.is_empty() {
        let numbers = left.iter().map(|(detail, _)| detail.finding.number);
        summary.push_str(&format!(
            prompts::template!(FIX_NOT_INCLUDED),
            start = start,
            findings = labels(numbers)
        ));
    }
    FixScope { request, summary }
}

fn labels(numbers: impl Iterator<Item = u32>) -> String {
    let labels: Vec<String> = numbers.map(finding_label).collect();
    labels.join(", ")
}

fn entry(detail: &FindingDetail, freshness: Freshness) -> String {
    let finding = &detail.finding;
    let data = json!({
        "check": finding.check,
        "severity": finding.severity,
        "at": location(finding, freshness),
        "problem": detail.text.problem,
        "evidence": detail.text.evidence,
        "suggestion": detail.text.suggestion,
    });
    let label = finding_label(finding.number);
    let block = untrusted(&label, &markdown(&data));
    let untested = finding.state == FindingState::NotChecked;
    match freshness {
        Freshness::Outdated { reason } => format!(
            prompts::template!(FIX_OUTDATED),
            label = label,
            reason = reason,
            block = block
        ),
        _ if untested => format!(
            prompts::template!(FIX_NOT_CONFIRMED),
            label = label,
            block = block
        ),
        _ => block,
    }
}

/// `path:line`, with the line where the preview found it.
fn location(finding: &ReviewFinding, freshness: Freshness) -> Option<String> {
    let line = match freshness {
        Freshness::Ready { line } => line,
        _ => finding.line,
    };
    Some(place_text(finding.path.as_deref()?, line))
}

/// What the planner of a fix is told about its plans.
/// `code_tasks_bound` asks that each code task names a finding.
pub fn fix_planning_rules(findings: &[u32], code_tasks_bound: bool) -> String {
    let code = match code_tasks_bound {
        true => prompts::FIX_CODE_TASK_RULE,
        false => "",
    };
    format!(
        prompts::template!(FIX_PLANNING_RULES),
        findings = labels(findings.iter().copied()),
        code = code
    )
}

/// Why `specs` is no plan of the fix of `findings`. Generated options, gates
/// and integration tasks are not looked at.
pub fn fix_plan_refusal(
    specs: &[TaskContract],
    findings: &[u32],
    code_tasks_bound: bool,
) -> Option<String> {
    let known: BTreeSet<String> = findings.iter().copied().map(finding_label).collect();
    let authored: Vec<&TaskContract> = specs.iter().filter(|task| authored(task)).collect();
    let mut problems = missing_findings(&authored, &known);
    problems.extend(authored.iter().flat_map(|task| unknown_ids(task, &known)));
    if code_tasks_bound {
        let unbound = authored.iter().filter(|task| task.changes_code());
        problems.extend(unbound.filter_map(|task| unbound_task(task, &known)));
    }
    let findings = labels(findings.iter().copied());
    (!problems.is_empty()).then(|| {
        format!(
            prompts::template!(FIX_PLAN_REFUSED),
            findings = findings,
            problems = problems.join("\n")
        )
    })
}

fn authored(task: &TaskContract) -> bool {
    !task.quality_gate && task.options_for.is_none() && !task.integration_batch
}

fn criterion_ids(task: &TaskContract) -> impl Iterator<Item = &str> {
    let criteria = task.acceptance_criteria.iter();
    criteria.map(|criterion| criterion.id.as_str())
}

/// Whether a task the planner wrote names finding `number` as a criterion.
pub(in crate::lean) fn plan_names_finding(tasks: &[TaskContract], number: u32) -> bool {
    let label = finding_label(number);
    let mut tasks = tasks.iter().filter(|task| authored(task));
    tasks.any(|task| criterion_ids(task).any(|id| id == label))
}

fn missing_findings(tasks: &[&TaskContract], known: &BTreeSet<String>) -> Vec<String> {
    let named: BTreeSet<&str> = tasks.iter().flat_map(|task| criterion_ids(task)).collect();
    let missing = known.iter().filter(|id| !named.contains(id.as_str()));
    let problem = |id| format!(prompts::template!(FIX_FINDING_MISSING), id = id);
    missing.map(problem).collect()
}

/// The criteria of `task` that read like a finding and name none of the fix.
fn unknown_ids(task: &TaskContract, known: &BTreeSet<String>) -> Vec<String> {
    let finding_like = |id: &&str| {
        let number = id.strip_prefix('F').unwrap_or_default();
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    };
    let ids = criterion_ids(task).filter(finding_like);
    let unknown = ids.filter(|id| !known.contains(*id));
    let problem = |id| {
        format!(
            prompts::template!(FIX_FINDING_UNKNOWN),
            task = task.id,
            id = id
        )
    };
    unknown.map(problem).collect()
}

fn unbound_task(task: &TaskContract, known: &BTreeSet<String>) -> Option<String> {
    let bound = criterion_ids(task).any(|id| known.contains(id));
    (!bound).then(|| format!(prompts::template!(FIX_TASK_UNBOUND), task = task.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, change: &str, criteria: &[&str]) -> TaskContract {
        let criteria: Vec<_> = criteria
            .iter()
            .map(|id| json!({"id": id, "text": "checked"}))
            .collect();
        let task = json!({"id": id, "title": id, "goal": id, "kind": "implementation",
            "change_kind": change, "acceptance_criteria": criteria});
        serde_json::from_value(task).unwrap()
    }

    #[test]
    fn every_finding_is_named_and_no_other() {
        let plan = [task("a", "code", &["F1", "C1"]), task("b", "none", &["F9"])];
        let problem = fix_plan_refusal(&plan, &[1, 2], true).unwrap();
        assert!(problem.contains("F2 is not the id"), "{problem}");
        assert!(problem.contains("`b` names F9"), "{problem}");
        assert_eq!(
            fix_plan_refusal(&[task("a", "code", &["F1", "F2"])], &[1, 2], true),
            None
        );
    }

    #[test]
    fn only_authored_code_tasks_have_to_name_a_finding() {
        let mut generated = [
            task("gate", "code", &["F7"]),
            task("options", "code", &["C1"]),
            task("integration", "code", &["C1"]),
        ];
        generated[0].quality_gate = true;
        generated[1].options_for = Some("a".into());
        generated[2].integration_batch = true;
        let mut plan = vec![task("a", "code", &["F1"]), task("docs", "none", &["C1"])];
        plan.extend(generated);
        assert_eq!(fix_plan_refusal(&plan, &[1], true), None);

        plan.push(task("extra", "code", &["C1"]));
        let problem = fix_plan_refusal(&plan, &[1], true).unwrap();
        assert!(problem.contains("code task `extra`"), "{problem}");
        assert_eq!(fix_plan_refusal(&plan, &[1], false), None);
    }
}
