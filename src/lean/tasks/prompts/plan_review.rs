use super::*;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::prompts;

pub fn plan_review_prompt(project: &str, request: &str, plan: &[TaskContract]) -> String {
    render_candidate_review(project, request, plan, true, &mut TurnInputs::embedded())
}

pub fn plan_review_followup(request: &str, plan: &[TaskContract]) -> String {
    render_candidate_review("", request, plan, false, &mut TurnInputs::embedded())
}

pub(crate) fn render_candidate_review(
    project: &str,
    request: &str,
    plan: &[TaskContract],
    initial: bool,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.block(prompts::REQUEST_LABEL, request, ReadFor::Review);
    let contracts = plan_text(plan, inputs);
    render_plan_review(project, &request, &contracts, plan, initial)
}

fn render_plan_review(
    project: &str,
    request: &str,
    contracts: &str,
    plan: &[TaskContract],
    initial: bool,
) -> String {
    // Section order is fixed: context -> checks -> conditional rules ->
    // output format last.
    if initial {
        format!(
            prompts::template!(PLAN_REVIEW_PROMPT),
            project = project,
            request = request,
            plan = contracts,
            checks = plan_checks(plan),
            generated_nodes = generated_nodes_section(plan),
            extra_rules = extra_review_rules(plan),
            review_format = prompts::PLAN_REVIEW_FORMAT,
        )
    } else {
        format!(
            prompts::template!(PLAN_REVIEW_FOLLOWUP),
            new_messages = if request.is_empty() {
                String::new()
            } else {
                format!(prompts::template!(NEW_USER_MESSAGES), request)
            },
            plan = contracts,
            // Generated-node rules were explained on the first review; a
            // re-review does not repeat them.
            generated_nodes = String::new(),
            extra_rules = extra_review_rules(plan),
            review_format = prompts::PLAN_REVIEW_FORMAT,
        )
    }
}

/// The explicit checks list plus the code-transition rule, emitted only for
/// plans that actually change code.
fn plan_checks(plan: &[TaskContract]) -> String {
    let mut checks = String::from(prompts::PLAN_CHECKS);
    if plan
        .iter()
        .any(|task| task.change_kind() == ChangeKind::Code)
    {
        checks.push_str(prompts::CODE_TRANSITION_PLAN_CHECKS);
    }
    checks
}

/// Generated-node rules, shown only when the plan actually contains
/// runtime-generated nodes; code-review plans have none, so the section is
/// skipped for them.
fn generated_nodes_section(plan: &[TaskContract]) -> String {
    if !plan
        .iter()
        .any(|task| task.options_for.is_some() || task.quality_gate || task.integration_batch)
    {
        return String::new();
    }
    let mut section = String::from(prompts::GENERATED_NODES);
    if plan.iter().any(|task| task.integration_batch) {
        section.push_str(prompts::NO_QUALITY_GATES_NODE_NOTE);
    }
    section
}

/// Conditional rules active for this plan: reading rules only when the plan
/// cites planning reports, review-graph safeguards only for code-review plans.
fn extra_review_rules(plan: &[TaskContract]) -> String {
    let mut rules = String::new();
    if plan.iter().any(|task| !task.planning_inputs.is_empty()) {
        rules.push_str(prompts::PREPARATION_REVIEW_RULES);
    }
    if plan
        .iter()
        .any(crate::lean::tasks::is_report_only_review_task)
    {
        rules.push_str(prompts::CODE_REVIEW_PLAN_RULES);
    }
    rules
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_revision_delta(
    project: &str,
    request: &str,
    plan: &[TaskContract],
    baseline: &[Value],
    approved: ApprovedWork<'_>,
    reason: &str,
    initial: bool,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.reference(prompts::REQUEST_LABEL, request, ReadFor::Reference);
    let baseline: Vec<_> = baseline
        .iter()
        .map(|entry| {
            serde_json::from_value::<TaskContract>(entry.clone())
                .map_or_else(|_| entry.clone(), |task| plan_entry(&task))
        })
        .collect();
    let current: Vec<_> = plan.iter().map(plan_entry).collect();
    let graph: Vec<_> = plan.iter().map(|task| serde_json::json!({
        "id":task.id, "kind":task.kind, "depends_on":task.depends_on,
        "options_for":task.options_for, "quality_gate":task.quality_gate, "deferred":task.deferred
    })).collect();
    let delta = contract_changes(&baseline, &current);
    let changes = inputs.block(
        "Changed contracts and criteria",
        &crate::lean::prompt_context::markdown(&delta),
        ReadFor::Review,
    );
    let earlier = inputs.reference(
        "Earlier contracts",
        &crate::lean::prompt_context::markdown(&baseline),
        ReadFor::Reference,
    );
    let candidate = inputs.reference(
        "Exact candidate contracts",
        &crate::lean::prompt_context::markdown(&current),
        ReadFor::Reference,
    );
    let body = format!(
        prompts::template!(PLAN_REVISION_DELTA_BODY),
        graph = crate::lean::prompt_context::untrusted(
            "Complete candidate task graph",
            &crate::lean::prompt_context::markdown(&graph)
        ),
        changes = changes,
        earlier = earlier,
        candidate = candidate,
        kept = listed(approved.kept),
        redone = listed(approved.redone),
        revision_context = reason,
    );
    render_revision_prompt(project, &request, &body, plan, initial)
}

fn contract_changes(baseline: &[Value], current: &[Value]) -> Vec<Value> {
    let index = |rows: &[Value]| {
        rows.iter()
            .filter_map(|row| row["id"].as_str().map(|id| (id.to_owned(), row.clone())))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = index(baseline);
    let after = index(current);
    before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| {
            let (Some(old), Some(new)) = (before.get(id), after.get(id)) else {
                return Some(
                    serde_json::json!({"task":id,"before":before.get(id),"after":after.get(id)}),
                );
            };
            let old = old.as_object()?;
            let new = new.as_object()?;
            let changes: serde_json::Map<_, _> = old
                .keys()
                .chain(new.keys())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .filter(|key| old.get(*key) != new.get(*key))
                .map(|key| {
                    let from = old.get(key);
                    let to = new.get(key);
                    let value = if key == "acceptance_criteria" {
                        let from = from
                            .and_then(Value::as_array)
                            .map_or(&[][..], Vec::as_slice);
                        let to = to.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                        serde_json::json!(contract_changes(from, to))
                    } else {
                        serde_json::json!({"before":from,"after":to})
                    };
                    (key.clone(), value)
                })
                .collect();
            (!changes.is_empty()).then(|| serde_json::json!({"task":id,"changes":changes}))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn criterion_delta_omits_unchanged_contract_material() {
    let before = serde_json::json!([{"id":"writer","goal":"retain goal","acceptance_criteria":[
        {"id":"A","text":"old proof"},{"id":"B","text":"retained proof"}
    ]}]);
    let mut after = before.clone();
    after[0]["acceptance_criteria"][0]["text"] = serde_json::json!("new proof");
    let delta = contract_changes(before.as_array().unwrap(), after.as_array().unwrap());
    let serialized = serde_json::to_string(&delta).unwrap();
    assert!(serialized.contains("old proof") && serialized.contains("new proof"));
    assert!(!serialized.contains("retain goal") && !serialized.contains("retained proof"));
}

/// The plan as the reviewer reads it: compact JSON. Tasks the runtime adds
/// itself (options, quality gates) are listed without their standard goals;
/// the reviewer checks that they exist, not their boilerplate.
fn plan_text(plan: &[TaskContract], inputs: &mut TurnInputs) -> String {
    let entries: Vec<_> = plan.iter().map(plan_entry).collect();
    let body = crate::lean::prompt_context::markdown(&entries);
    let Some(contracts) = inputs.offload(prompts::PROPOSED_PLAN_LABEL, &body, ReadFor::Review)
    else {
        return crate::lean::prompt_context::untrusted(prompts::PROPOSED_PLAN_LABEL, &body);
    };
    let index: Vec<_> = plan
        .iter()
        .map(|task| {
            serde_json::json!({
                "id": task.id,
                "depends_on": task.depends_on,
            })
        })
        .collect();
    format!(
        "{}\n{contracts}",
        crate::lean::prompt_context::untrusted(
            "Candidate task graph",
            &crate::lean::prompt_context::markdown(&index),
        )
    )
}

fn plan_entry(task: &TaskContract) -> Value {
    if task.integration_batch {
        return serde_json::json!({
            "id": task.id,
            "title": task.title,
            "kind": task.kind,
            "change_kind": task.change_kind(),
            "depends_on": task.depends_on,
            "integration_batch": true,
            "deferred": task.deferred,
            "added_by_runtime": true,
        });
    }
    if task.options_for.is_none() && !task.quality_gate {
        return serde_json::to_value(task).unwrap_or_default();
    }
    serde_json::json!({
        "id": task.id,
        "title": task.title,
        "kind": task.kind,
        "change_kind": task.change_kind(),
        "depends_on": task.depends_on,
        "options_for": task.options_for,
        "result_inputs": task.result_inputs,
        "planning_inputs": task.planning_inputs,
        "open_decisions": task.open_decisions,
        "quality_gate": task.quality_gate,
        "deferred": task.deferred,
        "added_by_runtime": true,
    })
}

/// Review of a plan revision. A resumed reviewer has the plan already; either
/// way the earlier contracts are repeated only for tasks the revision changed
/// or removed, not for the whole plan.
/// What a revision does with approved work: the tasks it keeps and those it
/// sends back to work.
pub struct ApprovedWork<'a> {
    pub kept: &'a [String],
    pub redone: &'a [String],
}

pub fn plan_revision_review_prompt(
    project: &str,
    request: &str,
    plan: &[TaskContract],
    baseline: &[Value],
    approved: ApprovedWork<'_>,
    reason: &str,
    initial: bool,
) -> String {
    render_revision_review(
        project,
        request,
        plan,
        baseline,
        approved,
        reason,
        initial,
        &mut TurnInputs::embedded(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_revision_review(
    project: &str,
    request: &str,
    plan: &[TaskContract],
    baseline: &[Value],
    approved: ApprovedWork<'_>,
    reason: &str,
    initial: bool,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.block(prompts::REQUEST_LABEL, request, ReadFor::Review);
    let contracts = plan_text(plan, inputs);
    let current: Vec<Value> = plan
        .iter()
        .filter_map(|task| serde_json::to_value(task).ok())
        .collect();
    let previous: Vec<_> = baseline
        .iter()
        .filter(|spec| !current.contains(spec))
        .collect();
    let body = format!(
        prompts::template!(PLAN_REVISION_SCOPE_BODY),
        ids = plan
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        earlier = inputs.block(
            prompts::EARLIER_CONTRACTS_LABEL,
            &crate::lean::prompt_context::markdown(&previous),
            ReadFor::Review,
        ),
        kept = listed(approved.kept),
        redone = listed(approved.redone),
        revision_context = reason,
    );
    let plan_slot = format!("{contracts}\n\n{body}");
    render_revision_prompt(project, &request, &plan_slot, plan, initial)
}

fn listed(ids: &[String]) -> String {
    if ids.is_empty() {
        prompts::NONE.to_owned()
    } else {
        ids.join(", ")
    }
}

/// Unified layout for both revision variants (delta and scope): the variant
/// body replaces the plan slot, checks and rules follow, and the output
/// format is always last.
fn render_revision_prompt(
    project: &str,
    request: &str,
    plan_slot: &str,
    plan: &[TaskContract],
    initial: bool,
) -> String {
    let opening = if initial {
        format!(
            prompts::template!(PLAN_REVISION_OPENING),
            project = project,
            request = request,
        )
    } else {
        format!(
            prompts::template!(PLAN_REVISION_RESUMED_OPENING),
            new_messages = if request.is_empty() {
                String::new()
            } else {
                format!(prompts::template!(NEW_USER_MESSAGES), request)
            },
        )
    };
    format!(
        prompts::template!(PLAN_REVISION_REVIEW_PROMPT),
        opening = opening,
        plan = plan_slot,
        checks = plan_checks(plan),
        generated_nodes = if initial {
            generated_nodes_section(plan)
        } else {
            String::new()
        },
        extra_rules = extra_review_rules(plan),
        revision_rules = prompts::PLAN_REVISION_REVIEW_RULES,
        review_format = prompts::PLAN_REVIEW_FORMAT,
    )
}

pub fn plan_rejected(findings: &[Value]) -> String {
    format!(prompts::template!(PLAN_REJECTED), findings_text(findings))
}

pub fn audit_prompt(project: &str, request: &str, results: &str) -> String {
    render_result_audit(project, request, results, &mut TurnInputs::embedded())
}

pub(crate) fn render_result_audit(
    project: &str,
    request: &str,
    results: &str,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.block(prompts::AUDIT_REQUEST_LABEL, request, ReadFor::Review);
    let results = inputs.block(
        prompts::TASK_RESULT_INDEX_LABEL,
        results,
        ReadFor::Reference,
    );
    format!(
        prompts::template!(AUDIT_PROMPT),
        request,
        AUDIT_CHECKS,
        REVIEW_FORMAT,
        project = project,
        OUTSIDE = OUTSIDE,
        READ_ONLY_REVIEW = READ_ONLY_REVIEW,
        REVIEW_RULES = REVIEW_RULES,
        results = results
    )
}

pub(in crate::lean) fn final_scope_audit_prompt(
    project: &str,
    request: &str,
    results: &str,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.block(prompts::REVIEW_SCOPE_LABEL, request, ReadFor::Review);
    let results = inputs.block(
        prompts::CANDIDATE_RESULT_INDEX_LABEL,
        results,
        ReadFor::Review,
    );
    format!(
        prompts::template!(FINAL_SCOPE_AUDIT_PROMPT),
        project = project,
        OUTSIDE = OUTSIDE,
        request = request,
        results = results,
        REVIEW_FORMAT = REVIEW_FORMAT
    )
}

pub fn audit_followup(request: &str, results: &str) -> String {
    render_audit_continuation(request, results, &mut TurnInputs::embedded())
}

pub(crate) fn render_audit_continuation(
    request: &str,
    results: &str,
    inputs: &mut TurnInputs,
) -> String {
    let request = inputs.block(prompts::AUDIT_CONTINUATION_LABEL, request, ReadFor::Review);
    let results = inputs.block(
        prompts::TASK_RESULT_INDEX_LABEL,
        results,
        ReadFor::Reference,
    );
    format!(
        prompts::template!(AUDIT_FOLLOWUP),
        if request.is_empty() {
            String::new()
        } else {
            format!(prompts::template!(NEW_USER_MESSAGES), request)
        },
        AUDIT_CHECKS,
        REVIEW_FORMAT,
        READ_ONLY_REVIEW = READ_ONLY_REVIEW,
        REVIEW_RULES = REVIEW_RULES,
        results = results
    )
}

const AUDIT_CHECKS: &str = prompts::AUDIT_CHECKS;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn candidate_and_baseline_pages_are_the_review_snapshot() {
        let (_dir, core, conversation) = crate::lean::agent_tools::tests::core();
        let spec = |goal: String| {
            json!({
                "id":"owner", "title":"Owner", "kind":"implementation", "goal":goal,
                "change_kind":"code", "depends_on":[],
                "acceptance_criteria":[{"id":"C1","text":"The wording is exact"}],
            })
        };
        let baseline = spec("accepted baseline é👩‍💻\n".repeat(900));
        let tasks = core
            .store
            .add_plan(&conversation, std::slice::from_ref(&baseline))
            .unwrap();
        let candidate = spec("candidate draft é👩‍💻\n".repeat(900));
        let candidate: TaskContract = serde_json::from_value(candidate).unwrap();
        let mut inputs = TurnInputs::default();
        let prompt = render_revision_review(
            "project",
            "Preserve the required behavior",
            &[candidate],
            &[baseline],
            ApprovedWork {
                kept: &[],
                redone: &[],
            },
            "revise owner",
            true,
            &mut inputs,
        );
        assert!(prompt.contains("id: owner"));
        assert!(!prompt.contains("candidate draft"));
        assert!(!prompt.contains("accepted baseline"));
        assert!(inputs.require_reads("review").is_err());
        let turn = core
            .store
            .start_turn(
                &conversation,
                crate::lean::PLAN_REVIEWER,
                "fixture",
                0,
                Some(&tasks[0].plan_id),
            )
            .unwrap();
        let read = |inputs: &mut TurnInputs, input: &str| {
            let mut body = String::new();
            let mut cursor = Value::Null;
            loop {
                let page = inputs
                    .read(&turn.id, &json!({"input":input,"cursor":cursor}))
                    .unwrap();
                body.push_str(page["text"].as_str().unwrap());
                if page["complete"] == true {
                    return body;
                }
                cursor = page["cursor"].clone();
            }
        };
        let draft = read(&mut inputs, "input-1");
        assert!(draft.contains("candidate draft"));
        assert!(!draft.contains("accepted baseline"));
        assert!(
            inputs
                .require_reads("review")
                .unwrap_err()
                .to_string()
                .contains("input-2")
        );
        let previous = read(&mut inputs, "input-2");
        assert!(previous.contains("accepted baseline"));
        assert!(!previous.contains("candidate draft"));
        inputs.require_reads("review").unwrap();
    }
}
