//! Small role-specific schemas keep process control out of task prompts.
use crate::config::OwnAgents;
use crate::lean::prompts;
use crate::lean::tasks::OptionalAgent;
use serde_json::{Value, json};

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

/// `addressed`: the open comments an orchestrator's answer settles.
pub(super) fn addressed() -> Value {
    json!({"type":"array","items":object(
        json!({"id":{"type":"integer","description":prompts::ADDRESSED_ID},"how":{"type":"string","description":prompts::ADDRESSED_HOW}}),
        &["id", "how"],
    ),"description":prompts::ADDRESSED_COMMENTS_DESCRIPTION})
}

pub(super) fn audit_response() -> Value {
    let finding = object(
        json!({
            "id":{"type":"integer","minimum":1,"description":"Finding number in this audit"},
            "status":{"enum":["forwarded","blocked","resolved"]},
            "reason":{"type":"string","description":"The next step, blocker, or evidence that resolves the finding"}
        }),
        &["id", "status", "reason"],
    );
    let mut schema = object(
        json!({
            "audit_ref":{"type":"string","description":"The audit:<seq> bound to this turn; omit when the turn has exactly one rejected audit and the runtime fills it in."},
            "findings":{"type":"array","items":finding}
        }),
        &["findings"],
    );
    schema["description"] =
        "Required after a rejected audit. List one disposition per finding in the bound audit."
            .into();
    schema
}

/// `ask_user`: a question with the choices the user picks from.
pub(super) fn question() -> Value {
    let choice = object(
        json!({"label":{"type":"string"},"description":{"type":"string","description":prompts::QUESTION_DESCRIPTION}}),
        &["label"],
    );
    json!({
        "context":{"type":"string","description":prompts::QUESTION_CONTEXT},
        "question":{"type":"string"},
        "options":{"type":"array","minItems":2,"maxItems":6,"items":choice}
    })
}

/// `submit_requirements`: the optional agents the work needs, and why. `own`
/// holds those that the user added.
pub(super) fn suggested_agents(own: &OwnAgents) -> Value {
    let shipped = OptionalAgent::SHIPPED.iter();
    let shipped = shipped.map(|agent| (agent.name(), agent.purpose()));
    let own = own
        .iter()
        .map(|(name, agent)| (name.as_str(), agent.task.as_str()));
    let (names, purposes): (Vec<_>, Vec<_>) = shipped
        .chain(own)
        .map(|(name, purpose)| (name, format!("{name}: {purpose}")))
        .unzip();
    let description = format!(
        "{}:\n{}",
        prompts::TOOL_SUBMIT_REQUIREMENTS_AGENTS,
        purposes.join("\n")
    );
    let reason = prompts::TOOL_SUBMIT_REQUIREMENTS_AGENT_REASON;
    let suggested = object(
        json!({
            "agent":{"enum":names},
            "reason":{"type":"string","description":reason}
        }),
        &["agent", "reason"],
    );
    json!({"type":"array","items":suggested,"description":description})
}

/// `start_code_review`: what to review, in the wire form of the review scope.
pub(super) fn scope() -> Value {
    let text = json!({"type":"string","minLength":1});
    let one = |kind: &str, value: Value| object(json!({kind: value}), &[kind]);
    let range = object(json!({"from":text,"to":text}), &["from", "to"]);
    json!({"description":prompts::TOOL_START_CODE_REVIEW_SCOPE,"anyOf":[
        {"enum":["project","working_diff"]},
        one("paths", json!({"type":"array","minItems":1,"items":text})),
        one("symbol", text.clone()),
        one("commit", text.clone()),
        one("range", range),
    ]})
}

/// `select`: the options an options task weighed and the one it chose.
pub(super) fn selection() -> Value {
    let alternative = object(
        json!({"id":{"type":"string","description":prompts::SELECTION_ID},"approach":{"type":"string"},"tradeoffs":{"type":"string","description":prompts::SELECTION_TRADEOFFS}}),
        &["id", "approach", "tradeoffs"],
    );
    json!({
        "alternatives":{"type":"array","minItems":1,"maxItems":4,"items":alternative},
        "selected":{"type":"string","description":prompts::SELECTION_SELECTED},
        "ranking":{"type":"array","minItems":1,"maxItems":4,"uniqueItems":true,"items":{"type":"string"},"description":"Rank every alternative ID strongest first, including the only ID when one is viable."},
        "decisive_criterion":{"type":"string","description":"The task criterion or constraint that determined the selected option."},
        "ranking_override":{"type":"string","description":"Required when the chosen ID is below first place. Explain the concrete reason for overriding the ranking."},
        "rationale":{"type":"string","description":prompts::SELECTION_RATIONALE},
        "user_summary":{"type":"string","description":prompts::SELECTION_USER_SUMMARY}
    })
}

/// `review`: one entry per listed check and the problems found; the runtime
/// derives the verdict.
pub(super) fn review() -> Value {
    let check = object(
        json!({"status":{"enum":["ok","issue","blocked","n/a"]},"note":{"type":"string","description":prompts::REVIEW_NOTE},"evidence":{"type":"string","description":"Evidence id required for a criterion that inherited a reproduced finding through a plan revision."}}),
        &["status", "note"],
    );
    let scenario = object(
        json!({"scenario":{"type":"string"},"evidence":{"type":"string"}}),
        &["scenario", "evidence"],
    );
    let finding = object(
        json!({"reproduction":scenario.clone(),"check":{"type":"string","description":prompts::REVIEW_CHECK},"severity":{"enum":["critical","high","medium","low"],"description":prompts::REVIEW_SEVERITY},"issue":{"type":"string"},"where":{"type":"string","description":prompts::REVIEW_WHERE}}),
        &["check", "severity", "issue", "where"],
    );
    json!({
        "report":{"type":"string","description":prompts::REVIEW_REPORT},
        "checks":{"type":"object","additionalProperties":check,"description":prompts::REVIEW_CHECKS},
        "findings":{"type":"array","items":finding},
        "carry_findings":{"type":"array","items":object(json!({"id":{"type":"string"},"where":{"type":"string"}}), &["id"]),"description":"Retain an open finding by exact ID from previous_review. An optional corrected location keeps its identity and original evidence."},
        "resolution_evidence":{"type":"object","additionalProperties":scenario,"description":"For each resolved blocking reproduction, map its finding ID to the same scenario and new evidence (record_evidence) showing the reproduction no longer fails."},
        "resolved":{"type":"array","items":{"type":"string"},"description":prompts::REVIEW_RESOLVED_DESCRIPTION}
    })
}

/// `review` of a plan or an audit: the fixed checks of that reviewer and the
/// problems found; the runtime derives the verdict from both.
pub(super) fn fixed_checks_review(checks: &[(String, String)]) -> Value {
    let ids: Vec<_> = checks.iter().map(|(id, _)| id).collect();
    let settled: serde_json::Map<_, _> = checks
        .iter()
        .map(|(id, text)| {
            let mut check = object(
                json!({"status":{"enum":["ok","issue","blocked","n/a"]},"note":{"type":"string","description":prompts::REVIEW_NOTE}}),
                &["status", "note"],
            );
            check["description"] = json!(text);
            (id.clone(), check)
        })
        .collect();
    let mut review = plain_review();
    review["checks"] = json!({"type":"object","properties":settled,"required":ids,"additionalProperties":false,"description":prompts::REVIEW_CHECKS});
    let finding = &mut review["findings"]["items"];
    finding["properties"]["check"] = json!({"enum":ids,"description":prompts::REVIEW_CHECK});
    finding["required"] = json!(["check", "severity", "issue", "where"]);
    review
}

/// `review` of a code change: the problems found; the runtime approves when
/// none is critical, high or medium.
pub(super) fn plain_review() -> Value {
    let finding = object(
        json!({"severity":{"enum":["critical","high","medium","low"],"description":prompts::PLAIN_REVIEW_SEVERITY},"issue":{"type":"string"},"where":{"type":"string","description":prompts::PLAIN_REVIEW_WHERE}}),
        &["severity", "issue", "where"],
    );
    json!({
        "report":{"type":"string","description":prompts::PLAIN_REVIEW_REPORT},
        "findings":{"type":"array","items":finding,"description":prompts::PLAIN_REVIEW_FINDINGS}
    })
}

/// `report_findings`: a status per check of the part and the problems found.
pub(super) fn report_findings() -> Value {
    let finding = object(
        json!({"check":{"type":"string"},"severity":finding_severity(),"path":{"type":"string"},"line":{"type":"integer","minimum":1},"end_line":{"type":"integer","minimum":1},"problem":{"type":"string"},"evidence":{"type":"string"},"suggestion":{"type":"string"}}),
        &[
            "check",
            "severity",
            "path",
            "line",
            "end_line",
            "problem",
            "evidence",
            "suggestion",
        ],
    );
    let status = object(
        json!({"status":{"enum":["failed","passed","not_applicable"]},"note":{"type":"string","description":prompts::CHECK_STATUS_NOTE}}),
        &["status"],
    );
    json!({
        "checks":{"type":"object","additionalProperties":status},
        "findings":{"type":"array","items":finding}
    })
}

fn finding_severity() -> Value {
    json!({"enum":["critical","high","medium","low"],"description":prompts::FINDING_SEVERITY_SCALE})
}

/// `confirm_findings`: what testing each candidate finding showed.
pub(super) fn confirm_findings() -> Value {
    let decision = object(
        json!({
            "finding":{"type":"string"},
            "verdict":{"enum":["holds","rejected","not_checked"],"description":prompts::DECISION_VERDICT},
            "severity":{"enum":["critical","high","medium","low"],"description":prompts::DECISION_SEVERITY},
            "same_as":{"type":"string","description":prompts::DECISION_SAME_AS},
            "reason":{"type":"string"}
        }),
        &["finding", "verdict", "reason"],
    );
    json!({"decisions":{"type":"array","items":decision}})
}

/// A task as the planner writes it; the runtime derives everything else.
pub(super) fn planned_task() -> Value {
    object(
        json!({
            "id":{"type":"string","description":prompts::PLANNED_TASK_ID},
            "title":{"type":"string"},
            "goal":{"type":"string","description":prompts::PLANNED_TASK_GOAL},
            "kind":{"enum":KINDS},
            "depends_on":{"type":"array","items":{"type":"string"},"description":prompts::PLANNED_TASK_DEPENDENCIES_DESCRIPTION},

            "result_inputs":{"type":"array","items":object(json!({"alias":{"type":"string"},"result_ref":{"type":"string","description":prompts::PLANNED_TASK_RESULT_REF}}), &["alias","result_ref"])},
            "planning_inputs":{"type":"array","items":{"type":"string"},"description":"Optional exact planning report references for reviewer provenance. Include all decisions and requirements needed by the worker in the task itself."},
            "open_decisions":{"type":"array","items":{"type":"string","minLength":1},"description":"Unresolved task-local choices worth a separate Options turn. Omit for an already decided implementation."},
            "deferred":{"type":"boolean","description":prompts::PLANNED_TASK_DEFERRED},
            "change_kind":{"enum":["none","artifact","code"],"description":prompts::PLANNED_TASK_CHANGE_KIND},
            "outputs":{"type":"array","items":{"type":"string"},"description":prompts::PLANNED_TASK_OUTPUTS_DESCRIPTION},
            "delivery":{"enum":["untracked"],"description":prompts::PLANNED_TASK_DELIVERY},
            "acceptance_criteria":{"type":"array","minItems":1,"items":object(json!({"id":{"type":"string","description":prompts::ACCEPTANCE_CRITERION_ID_DESCRIPTION},"text":{"type":"string"}}), &["id","text"])},
            "section":{"type":"string"},
            "summary":{"type":"string","description":prompts::PLANNED_TASK_SUMMARY}
        }),
        &[
            "id",
            "title",
            "goal",
            "kind",
            "change_kind",
            "acceptance_criteria",
            "summary",
        ],
    )
}

/// The work kinds a planned task may have; orchestration belongs to the
/// runtime's own role.
const KINDS: [&str; 11] = [
    "options",
    "planning",
    "architecture",
    "implementation",
    "code_quality",
    "testing",
    "security_performance",
    "research",
    "writing",
    "analysis",
    "delivery",
];

/// The properties of `revise_plan`; the plan and its revision are the ones
/// the Planner was shown.
pub(super) fn revision() -> Value {
    json!({
        "base_revision":{"type":"integer","minimum":0,"description":"Accepted revision shown in the plan snapshot. Optional: verified against the turn binding when provided; taken from it when omitted."},
        "scope":{"type":"string","description":prompts::REVISION_SCOPE},
        "reason":{"type":"string","description":prompts::REVISION_REASON},
        "tasks":{"type":"array","items":planned_task(),"description":prompts::REVISION_TASKS},
        "patches":{"type":"array","items":object(json!({
            "task":{"type":"string"},
            "goal":{"type":"string"},
            "depends_on":{"type":"array","items":{"type":"string"}},
            "open_decisions":{"type":"array","items":{"type":"string","minLength":1},"description":"Explicitly [] to close all decisions for this task. Omit to preserve."},
            "criteria":{"type":"object","additionalProperties":{"type":"string"},"description":"Replacement spelt by existing criterion id."},
            "add_criteria":{"type":"array","items":object(json!({"id":{"type":"string"},"text":{"type":"string"}}), &["id","text"])}
        }), &["task"])},
        "witnesses":{"type":"array","items":plan_witness(),"description":"Optional quantitative assertions checked before independent review. Supply expected match counts."},
        "finding_actions":{"type":"array","items":object(json!({
            "task":{"type":"string"},"finding":{"type":"string"},"reason":{"type":"string"},
            "destination":object(json!({"task":{"type":"string"},"criterion":{"type":"string"}}), &["task","criterion"])
        }), &["task","finding","reason"]),"description":"Require independent review to supersede an invalid reproduction or transfer its proof to a named criterion on another task. Omit destination to supersede."},
        "retire":{"type":"array","items":{"type":"string"},"description":prompts::REVISION_RETIRE_DESCRIPTION},
        "replacements":{"type":"object","additionalProperties":{"type":"string"},"description":prompts::REVISION_REPLACEMENTS_DESCRIPTION},
        "redo":{"type":"array","items":{"type":"string"},"description":prompts::REVISION_REDO_DESCRIPTION}
    })
}

pub(super) fn plan_witness() -> Value {
    let commit = json!({"type":"string","description":"Full immutable Git commit ID."});
    let expected = json!({"type":"integer","minimum":0});
    json!({"oneOf":[
        object(json!({
            "kind":{"enum":["search"]},"commit":commit,"pattern":{"type":"string"},
            "paths":{"type":"array","items":{"type":"string"}},"expected":expected,"expected_files":expected
        }), &["kind","commit","pattern"])
    ]})
}

#[cfg(test)]
mod filesystem_tests {
    use super::*;

    #[test]
    fn tasks_expose_outputs_and_dependencies_without_path_allowlists() {
        let schema = planned_task();
        assert!(schema["properties"].get("scope").is_none());
        assert!(schema["properties"].get("outputs").is_some());
        assert!(schema["properties"].get("depends_on").is_some());
    }
}
