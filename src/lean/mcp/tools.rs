use super::gateway::{
    ASK, ASK_USER, REVIEW, START_CODE_REVIEW, SUBMIT_PLAN, SUBMIT_REFRAMING, SUBMIT_REQUIREMENTS,
    State, TOOL, WAIT,
};
use super::{judged, schema};
use crate::config::OwnAgents;
use crate::lean::prompts;
use serde_json::{Value, json};

pub(super) type ToolSpec = (String, Value, Vec<&'static str>);

/// The roles that review a plan, an audit or a code change, not one task.
fn plain_reviewer(role: &str) -> bool {
    matches!(role, "plan-reviewer" | "auditor") || role.starts_with("code-review:")
}

pub(crate) fn allowed_tools(role: &str) -> Vec<&'static str> {
    let mut names = judged::role_tools(role).unwrap_or_else(|| role_tools(role));
    if matches!(role, "planner" | "plan-reviewer") {
        names.push("inspect_plan_witness");
    }
    if names.contains(&"current_turn") {
        names.push("read_turn_input");
    }
    if names.contains(&"current_turn")
        && !role.starts_with("planning-")
        && !matches!(role, "orchestrator" | "comment-orchestrator" | "planner")
        && !names.contains(&"record_evidence")
    {
        names.push("record_evidence");
    }
    names
}

fn role_tools(role: &str) -> Vec<&'static str> {
    if let Some((_, reviewer)) = crate::lean::task_role(role) {
        return task_tools(reviewer);
    }
    match role {
        "orchestrator" | "comment-orchestrator" => orchestrator_tools(),
        "planner" => vec![
            SUBMIT_PLAN,
            ASK_USER,
            "revise_plan",
            "preview_plan_revision",
            "read_dependency_result",
            "read_planning_result",
            "consult_planning",
            "read_plan_context",
            "read_audit",
            TOOL,
            "get_images",
            "read_evidence",
            "current_turn",
            "read_task_contract",
        ],
        "auditor" => vec![
            REVIEW,
            "read_plan_context",
            "read_audit",
            "read_dependency_result",
            "read_planning_result",
            "get_images",
            "read_evidence",
            "current_turn",
            "read_task_contract",
        ],
        _ if role.starts_with("planning-") => {
            vec![TOOL, "current_turn", "read_planning_result", "get_images"]
        }
        _ if role.starts_with("code-review:") => vec![
            REVIEW,
            "get_images",
            "read_dependency_result",
            "read_evidence",
            "current_turn",
            "read_plan_context",
            "read_task_contract",
        ],
        _ if plain_reviewer(role) => vec![
            REVIEW,
            "get_images",
            "read_dependency_result",
            "read_planning_result",
            "read_evidence",
            "current_turn",
            "read_plan_context",
            "read_task_contract",
            "read_audit",
        ],
        _ => vec![TOOL],
    }
}

pub(super) fn scoped_tools(state: &State) -> Vec<&'static str> {
    let role = &state.role;
    let mut names = allowed_tools(role);
    // Only a provider that reads images and a conversation that retains one
    // get the tool; the session capability flag covers every role.
    names.retain(|name| *name != "get_images" || state.images);
    if role.starts_with("planning-") || role == "planner" {
        // Both the on-demand consultation and its reader appear only when
        // planning reports are available to the turn.
        names.retain(|name| {
            !matches!(*name, "read_planning_result" | "consult_planning") || state.planning_reports
        });
    }
    if role == "auditor" {
        // The plan tools are refused in the runtime without a bound plan, and
        // `read_audit` has no valid audit_ref until a prior audit exists; the
        // prompt must never name a tool the schema withholds.
        names.retain(|name| {
            if state.has_plan {
                match *name {
                    "read_audit" => state.has_prior_audit,
                    "read_planning_result" => state.planning_reports,
                    _ => true,
                }
            } else {
                !matches!(
                    *name,
                    "read_plan_context"
                        | "read_task_contract"
                        | "read_dependency_result"
                        | "read_audit"
                        | "read_planning_result"
                )
            }
        });
    }
    if let Some((_, reviewer)) = crate::lean::task_role(role)
        && let Some(task) = &state.contract
    {
        names.retain(|name| {
            if task.kind == crate::config::WorkKind::Options {
                // Options tasks work read-only: reviewers record no evidence.
                *name != "complete" && !(reviewer && *name == "record_evidence")
            } else {
                *name != "select"
            }
        });
        if reviewer && task.planning_inputs.is_empty() {
            names.retain(|name| *name != "read_planning_result");
        }
    }
    if matches!(role.as_str(), "orchestrator" | "comment-orchestrator") {
        if state.interviewing {
            // The interview has no plan, tasks or approval dialogs yet.
            names.retain(|name| {
                !matches!(
                    *name,
                    "answer_agent"
                        | "defer_to_user"
                        | "decide_approval"
                        | "retry_task"
                        | "resume_task"
                        | "request_replan"
                        | "read_dependency_result"
                        | "read_planning_result"
                        | "read_plan_context"
                        | "read_task_contract"
                        | "read_audit"
                        | "read_evidence"
                )
            });
        } else {
            names.retain(|name| !matches!(*name, SUBMIT_REQUIREMENTS | START_CODE_REVIEW));
        }
        // Scoped reframing mode (set from the real turn boundary) offers
        // `submit_reframing` and suppresses the generic requirements
        // finishing path; ordinary mode never lists it. A review of code needs
        // no reframing, so it can start from here.
        if state.reframing && state.interviewing {
            names.push(SUBMIT_REFRAMING);
            names.retain(|name| !matches!(*name, SUBMIT_REQUIREMENTS | ASK_USER));
        }
        // Both need finished work. Only the merge is also possible right after
        // delivery, before the session is finalized.
        if !state.session_actions {
            names.retain(|name| {
                *name != "create_session_pr"
                    && (!state.interviewing || *name != "merge_session_with_main")
            });
        }
    }
    if role == "planner" {
        // A running plan refuses a fresh draft; a draft refuses revisions.
        names.retain(|name| {
            if state.planner_revision && state.plan_running {
                *name != SUBMIT_PLAN
            } else if !state.planner_revision {
                *name != "revise_plan" && *name != "preview_plan_revision"
            } else {
                true
            }
        });
    }
    names
}

pub(super) fn scoped_tool_list(state: &State) -> Vec<Value> {
    let names = scoped_tools(state);
    let mut list = judged::tool_list(state);
    list.retain(|tool| {
        tool["name"]
            .as_str()
            .is_some_and(|name| names.contains(&name))
    });
    if names.contains(&SUBMIT_REFRAMING) {
        list.push(tool_json(SUBMIT_REFRAMING, &state.role, true));
    }
    if let Some(submit) = list
        .iter_mut()
        .find(|tool| tool["name"] == SUBMIT_REQUIREMENTS)
    {
        submit["inputSchema"]["properties"]["agents"] = schema::suggested_agents(&state.own_agents);
    }
    if matches!(state.role.as_str(), "orchestrator" | "comment-orchestrator") && state.interviewing
    {
        // The interview has no plan report to answer and no comments to
        // address; the schema must not offer the refused fields.
        if let Some(finish) = list.iter_mut().find(|tool| tool["name"] == "finish_turn")
            && let Some(properties) = finish["inputSchema"]["properties"].as_object_mut()
        {
            properties.remove("addressed");
            properties.remove("audit_response");
        }
    }
    if let Some(task) = &state.contract
        && !task.changes_code()
        && let Some(complete) = list.iter_mut().find(|tool| tool["name"] == "complete")
        && let Some(properties) = complete["inputSchema"]["properties"].as_object_mut()
    {
        properties.remove("size_exceptions");
    }
    if let Some(task) = &state.contract
        && !task.change_kind.has_delivery()
        && let Some(complete) = list.iter_mut().find(|tool| tool["name"] == "complete")
    {
        // A task without delivery never commits; its schema must neither
        // offer nor force a commit message.
        if let Some(required) = complete["inputSchema"]["required"].as_array_mut() {
            required.retain(|entry| entry != "commit_message");
        }
        if let Some(properties) = complete["inputSchema"]["properties"].as_object_mut() {
            properties.remove("commit_message");
        }
    }
    if let Some(task) = &state.contract
        && let Some(review) = list.iter_mut().find(|tool| tool["name"] == "review")
    {
        let checks = &mut review["inputSchema"]["properties"]["checks"];
        let check_schema = checks["additionalProperties"].clone();
        // The pinned selection for this turn's generation; without a
        // registered binding (legacy fixtures only) fall back to the
        // explicitly named shipped defaults.
        let obligations = match &state.review_selection {
            Some(selected) => crate::lean::tasks::obligations_for(task, selected),
            None => crate::lean::tasks::obligations_for(
                task,
                crate::lean::risks::default_for_task(task),
            ),
        };
        checks["properties"] = obligations
            .iter()
            .map(|(id, _)| (id.clone(), check_schema.clone()))
            .collect::<serde_json::Map<_, _>>()
            .into();
        checks["required"] = json!(obligations.iter().map(|(id, _)| id).collect::<Vec<_>>());
        checks["additionalProperties"] = false.into();
        review["inputSchema"]["properties"]["findings"]["items"]["properties"]["check"] =
            json!({"enum":obligations.iter().map(|(id, _)| id).collect::<Vec<_>>()});
        if !task.change_kind().has_delivery() {
            // The reviewed tree never changes, so no rerun can pass: findings
            // close through `resolved` alone.
            let properties = &mut review["inputSchema"]["properties"];
            if let Some(properties) = properties.as_object_mut() {
                properties.remove("resolution_evidence");
            }
            properties["resolved"]["description"] =
                json!(prompts::REPORT_REVIEW_RESOLVED_DESCRIPTION);
        }
    }
    list
}

/// Check the real serialized reviewer artifacts when a retained selection
/// predates the new admission budget. New selections are already bounded by
/// `validate_admission`; historical selections remain decodable, but an
/// execution that cannot fit the absolute MCP BODY is refused explicitly
/// instead of being truncated or silently dropping obligations.
pub(super) fn validate_review_transport(
    contract: &crate::lean::tasks::TaskContract,
    selection: &[(String, String)],
) -> crate::Result<()> {
    crate::config::review_risks::validate_selection_structure(
        selection
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )?;
    let accounting = crate::config::review_risks::account_selection(
        selection
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )?;
    if accounting.encoded_bytes <= crate::config::review_risks::MAX_RISK_SELECTION_BYTES
        && accounting.rendered_prompt_bytes()
            <= crate::config::review_risks::MAX_RISK_SELECTION_BYTES
    {
        return Ok(());
    }

    let state = State {
        role: format!("reviewer:{}", contract.id),
        contract: Some(contract.clone()),
        review_selection: Some(selection.to_vec()),
        ..State::default()
    };
    let schema = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1, "result":{"tools":scoped_tool_list(&state)}
    }))?;
    super::transport::ensure_body(schema.len(), "serialized review tool schema")?;

    let prompt = crate::lean::tasks::reviewer_prompt("", contract, "x", None, selection);
    let prompt = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1, "result":{"prompt":prompt}
    }))?;
    super::transport::ensure_body(prompt.len(), "serialized review prompt")?;

    let obligations = crate::lean::tasks::obligations_for(contract, selection);
    let checks = obligations
        .iter()
        .map(|(id, _)| (id.clone(), json!({"status":"ok", "note":"x"})))
        .collect::<serde_json::Map<_, _>>();
    let mut result = crate::lean::turn_result::task_tool_result(
        "review",
        &json!({"report":"x", "checks":checks, "findings":[]}),
    )?;
    let mut without_coverage = result.clone();
    if let crate::lean::turn_result::TurnResult::Review { verdict, .. } = &mut without_coverage {
        verdict.coverage.clear();
    }
    let discretionary = serde_json::to_vec(&without_coverage)?.len();
    let allowance = crate::config::review_risks::DISCRETIONARY_REVIEW_RESULT_BYTES;
    if let crate::lean::turn_result::TurnResult::Review { report, .. } = &mut result {
        report.push_str(&"x".repeat(allowance.saturating_sub(discretionary)));
    }
    let result = result.encode()?;
    let result = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1,
        "result":{"content":[{"type":"text", "text":result}]}
    }))?;
    super::transport::ensure_body(result.len(), "serialized review result")?;

    // Each artifact travels in its own body, so each is checked on its own;
    // summing them would refuse historical pins that still execute.
    Ok(())
}

fn task_tools(reviewer: bool) -> Vec<&'static str> {
    if reviewer {
        vec![
            REVIEW,
            ASK,
            WAIT,
            "read_dependency_result",
            "read_planning_result",
            "get_images",
            "read_evidence",
            "current_turn",
            "read_task_contract",
        ]
    } else {
        vec![
            "complete",
            "select",
            "report_blocker",
            ASK,
            WAIT,
            "read_dependency_result",
            "get_images",
            "record_evidence",
            "read_evidence",
            "current_turn",
            "read_task_contract",
        ]
    }
}

fn orchestrator_tools() -> Vec<&'static str> {
    vec![
        TOOL,
        "get_images",
        "current_turn",
        ASK_USER,
        SUBMIT_REQUIREMENTS,
        START_CODE_REVIEW,
        "read_dependency_result",
        "read_planning_result",
        "read_plan_context",
        "read_task_contract",
        "read_audit",
        "read_evidence",
        "answer_agent",
        "defer_to_user",
        "decide_approval",
        "retry_task",
        "resume_task",
        "request_replan",
        "create_session_pr",
        "merge_session_with_main",
    ]
}

const RETRY: &str = prompts::RETRY;

pub(crate) fn tool_list(role: &str) -> Vec<Value> {
    let orchestrator = matches!(role, "orchestrator" | "comment-orchestrator");
    allowed_tools(role)
        .iter()
        .map(|name| tool_json(name, role, orchestrator))
        .collect()
}

/// Read-only inspection tools default an omitted `turn` to the gate's active
/// turn; the result tools keep the id required to avoid cross-turn races.
pub(super) fn turn_defaults_to_active(name: &str) -> bool {
    name.starts_with("read_") || name == "get_images"
}

fn tool_json(name: &str, role: &str, orchestrator: bool) -> Value {
    let (description, fields, mut required) = tool_contract(name, role, orchestrator);
    if turn_defaults_to_active(name) {
        required.retain(|entry| *entry != "turn");
    }
    let mut properties = fields.as_object().unwrap().clone();
    if matches!(name, "complete" | "select") {
        properties.insert("evidence".into(),json!({"type":"array","maxItems":64,"items":{"type":"string"},"description":prompts::RESULT_EVIDENCE_DESCRIPTION}));
    }
    if name != "current_turn" {
        let description = if turn_defaults_to_active(name) {
            prompts::ACTIVE_TURN_OPTIONAL_DESCRIPTION
        } else if allowed_tools(role).contains(&"current_turn") {
            prompts::ACTIVE_TURN_WITH_RECOVERY_DESCRIPTION
        } else {
            prompts::ACTIVE_TURN_DESCRIPTION
        };
        properties.insert(
            "turn".into(),
            json!({"type":"string","description":description}),
        );
    }
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}

fn tool_contract(name: &str, role: &str, orchestrator: bool) -> ToolSpec {
    match name {
        "get_images" => (
            prompts::TOOL_GET_IMAGES.into(),
            json!({"offset":{"type":"integer","minimum":0,"default":0}}),
            vec!["turn"],
        ),
        "submit_plan" | "revise_plan" | "preview_plan_revision" => plan_contract(name),
        "report_findings" | "confirm_findings" => judged::contract(name),
        "answer_agent"
        | "defer_to_user"
        | "decide_approval"
        | "retry_task"
        | "resume_task"
        | "create_session_pr"
        | "merge_session_with_main"
        | "request_replan" => control_contract(name),
        _ => turn_contract(name, role, orchestrator),
    }
}

fn turn_contract(name: &str, role: &str, orchestrator: bool) -> ToolSpec {
    match name {
        "inspect_plan_witness" => (
            "Measure a source inventory at an immutable commit or test selection from an exact retained --list run.".into(),
            json!({"witness":schema::plan_witness()}),
            vec!["turn","witness"],
        ),
        "read_plan_context" => (
            prompts::TOOL_READ_PLAN_CONTEXT.into(),
            json!({"cursor":{"type":"string"}}),
            vec!["turn"],
        ),
        "read_task_contract" => (
            prompts::TOOL_READ_TASK_CONTRACT.into(),
            json!({"task":{"type":"string","description":"Task id to read; omit to read your own task."},"cursor":{"type":"string"}}),
            vec!["turn"],
        ),
        "read_audit" => (
            prompts::TOOL_READ_AUDIT.into(),
            json!({"audit_ref":{"type":"string"},"cursor":{"type":"string"}}),
            vec!["turn", "audit_ref"],
        ),
        "consult_planning" => (
            prompts::TOOL_CONSULT_PLANNING.into(),
            json!({"kind":{"enum":["analysis","architecture","ui_design"]},"question":{"type":"string"},"refresh":{"type":"boolean"}}),
            vec!["turn", "kind", "question"],
        ),
        "read_turn_input" => (
            prompts::TOOL_READ_TURN_INPUT.into(),
            json!({"input":{"type":"string"},"cursor":{"type":"string"}}),
            vec!["turn"],
        ),
        "read_planning_result" => (
            prompts::TOOL_READ_PLANNING_RESULT.into(),
            json!({"reference":{"type":"string"},"cursor":{"type":"string"}}),
            vec!["turn", "reference"],
        ),
        "current_turn" => (prompts::TOOL_CURRENT_TURN.into(), json!({}), vec![]),
        "report_blocker" => (
            prompts::TOOL_REPORT_BLOCKER.into(),
            json!({"report":{"type":"string"},"resume_condition":{"type":"string","description":prompts::TOOL_REPORT_BLOCKER_RESUME_CONDITION},"unblocked_work_remaining":{"type":"boolean","description":prompts::TOOL_REPORT_BLOCKER_UNBLOCKED_WORK_REMAINING}}),
            vec![
                "turn",
                "report",
                "resume_condition",
                "unblocked_work_remaining",
            ],
        ),
        "record_evidence" => (
            prompts::TOOL_RECORD_EVIDENCE.into(),
            json!({"label":{"type":"string","maxLength":160},"text":{"type":"string","maxLength":262144}}),
            vec!["turn", "label", "text"],
        ),
        "read_evidence" => (
            prompts::TOOL_READ_EVIDENCE.into(),
            json!({"evidence":{"type":"string"},"cursor":{"type":"string"}}),
            vec!["turn", "evidence"],
        ),
        "read_dependency_result" => (
            prompts::TOOL_READ_DEPENDENCY_RESULT.into(),
            json!({"source":{"enum":["current_worker_report","previous_review"]},"view":{"enum":["report","review"],"description":prompts::TOOL_READ_DEPENDENCY_RESULT_VIEW},"dependency":{"type":"string","description":prompts::TOOL_READ_DEPENDENCY_RESULT_DEPENDENCY},"result_ref":{"type":"string","description":prompts::TOOL_READ_DEPENDENCY_RESULT_RESULT_REF},"round":{"type":"integer","minimum":0,"description":prompts::TOOL_READ_DEPENDENCY_RESULT_ROUND},"cursor":{"type":"string"}}),
            vec!["turn"],
        ),
        "finish_turn" if orchestrator => (
            format!(prompts::template!(ORCHESTRATOR_FINISH_TURN), RETRY = RETRY),
            json!({"text":{"type":"string","description":prompts::TOOL_FINISH_TURN_TEXT},"addressed":schema::addressed(),"audit_response":schema::audit_response()}),
            vec!["turn", "text"],
        ),
        "finish_turn" if role == "planner" => (
            format!(prompts::template!(PLANNER_FINISH_TURN), RETRY = RETRY),
            json!({"text":{"type":"string","description":prompts::PLANNER_BLOCKER_DESCRIPTION},"addressed":schema::addressed(),"blocker":{"type":"boolean","description":prompts::PLANNER_FINISH_BLOCKER},"resume_condition":{"type":"string","description":prompts::PLANNER_FINISH_RESUME_CONDITION}}),
            vec!["turn", "text"],
        ),
        "finish_turn" => (
            format!(prompts::template!(FINISH_TURN), RETRY = RETRY),
            json!({"text":{"type":"string","description":prompts::TOOL_FINISH_TURN_TEXT}}),
            vec!["turn", "text"],
        ),
        "ask_user" => (
            format!(prompts::template!(TOOL_ASK_USER), RETRY = RETRY),
            schema::question(),
            vec!["turn", "context", "question", "options"],
        ),
        "submit_reframing" => (
            format!(prompts::template!(TOOL_SUBMIT_REFRAMING), RETRY = RETRY),
            json!({
                "expert_contrast":{"type":"string","description":prompts::TOOL_SUBMIT_REFRAMING_EXPERT_CONTRAST},
                "rawest_material":{"type":"string","description":prompts::TOOL_SUBMIT_REFRAMING_RAWEST_MATERIAL},
                "methods_and_tools":{"type":"string","description":prompts::TOOL_SUBMIT_REFRAMING_METHODS_AND_TOOLS},
                "independent_evidence":{"type":"string","description":prompts::TOOL_SUBMIT_REFRAMING_INDEPENDENT_EVIDENCE},
                "reframed_request":{"type":"string","description":prompts::TOOL_SUBMIT_REFRAMING_REFRAMED_REQUEST}
            }),
            vec!["turn", "expert_contrast", "rawest_material", "methods_and_tools", "independent_evidence", "reframed_request"],
        ),
        "submit_requirements" => (
            format!(prompts::template!(TOOL_SUBMIT_REQUIREMENTS), RETRY = RETRY),
            json!({
                "markdown":{"type":"string","description":prompts::TOOL_SUBMIT_REQUIREMENTS_MARKDOWN},
                "title":{"type":"string","description":prompts::TOOL_SUBMIT_REQUIREMENTS_TITLE},
                "branch":{"type":"string","description":prompts::TOOL_SUBMIT_REQUIREMENTS_BRANCH},
                "agents":schema::suggested_agents(&OwnAgents::new())
            }),
            vec!["turn", "markdown", "branch"],
        ),
        "start_code_review" => (
            format!(prompts::template!(TOOL_START_CODE_REVIEW), RETRY = RETRY),
            json!({
                "scope":schema::scope(),
                "looks_for":{"enum":["quality","security","both"],"description":prompts::TOOL_START_CODE_REVIEW_LOOKS_FOR},
                "reviewers":{"type":"integer","minimum":1,"description":prompts::TOOL_START_CODE_REVIEW_REVIEWERS},
                "low_severity":{"type":"boolean","description":prompts::TOOL_START_CODE_REVIEW_LOW_SEVERITY},
                "note":{"type":"string","description":prompts::TOOL_START_CODE_REVIEW_NOTE}
            }),
            vec!["turn", "scope", "note"],
        ),
        "complete" => (
            format!(prompts::template!(TOOL_COMPLETE), RETRY = RETRY),
            json!({"summary":{"type":"string","description":prompts::TOOL_COMPLETE_SUMMARY},"report":{"type":"string","description":prompts::TOOL_COMPLETE_REPORT},"commit_message":{"type":"string","description":prompts::TOOL_COMPLETE_COMMIT_MESSAGE},"size_exceptions":{"type":"array","items":{"type":"object","properties":{"place":{"type":"string"},"reason":{"type":"string"}},"required":["place","reason"],"additionalProperties":false},"description":prompts::TOOL_COMPLETE_SIZE_EXCEPTIONS}}),
            vec!["turn", "summary", "report", "commit_message"],
        ),
        "select" => (
            format!(prompts::template!(TOOL_SELECT), RETRY = RETRY),
            schema::selection(),
            vec![
                "turn",
                "alternatives",
                "selected",
                "ranking",
                "decisive_criterion",
                "rationale",
                "user_summary",
            ],
        ),
        "review" => review_contract(role),
        "ask" => (
            prompts::TOOL_ASK.into(),
            json!({"question":{"type":"string"}}),
            vec!["turn", "question"],
        ),
        "wait_for_answer" => (
            prompts::TOOL_WAIT_FOR_ANSWER.into(),
            json!({"note":{"type":"string","description":prompts::TOOL_WAIT_FOR_ANSWER_NOTE}}),
            vec!["turn"],
        ),
        _ => (
            format!(prompts::template!(FINISH_TURN), RETRY = RETRY),
            json!({"text":{"type":"string","description":prompts::TOOL_FINISH_TURN_TEXT}}),
            vec!["turn", "text"],
        ),
    }
}

fn review_contract(role: &str) -> ToolSpec {
    let settled = vec!["turn", "report", "checks", "findings"];
    if let Some(checks) = crate::lean::tasks::fixed_obligations(role) {
        return (
            format!(prompts::template!(FIXED_CHECKS_REVIEW_TOOL), RETRY = RETRY),
            schema::fixed_checks_review(&checks),
            settled,
        );
    }
    if plain_reviewer(role) {
        return (
            prompts::template!(PLAIN_REVIEW_TOOL).into(),
            schema::plain_review(),
            vec!["turn", "report", "findings"],
        );
    }
    (
        format!(prompts::template!(TASK_REVIEW_TOOL), RETRY = RETRY),
        schema::review(),
        settled,
    )
}

fn plan_contract(name: &str) -> ToolSpec {
    if name == "submit_plan" {
        let mut fields = json!({"document":{"type":"string","description":prompts::PLAN_DOCUMENT_DESCRIPTION},"tasks":{"type":"array","minItems":1,"items":schema::planned_task()},"keep":{"type":"array","items":{"type":"string"},"description":prompts::PLAN_KEPT_TASKS_DESCRIPTION}});
        fields["scope"] = json!({"type":"string","description":prompts::PLAN_SCOPE_DESCRIPTION});
        fields["addressed"] = schema::addressed();
        return (
            prompts::SUBMIT_PLAN_TOOL.into(),
            fields,
            vec!["turn", "document", "tasks"],
        );
    }
    let mut fields = schema::revision();
    if name == "revise_plan" {
        fields["addressed"] = schema::addressed();
    }
    (
        if name == "preview_plan_revision" {
            "Check a revision without submitting it. Inspect dependency changes, removed Options, criterion IDs, and witness failures.".into()
        } else {
            prompts::REVISE_PLAN_TOOL.into()
        },
        fields,
        vec!["turn", "reason", "retire"],
    )
}

fn control_contract(name: &str) -> ToolSpec {
    match name {
        "answer_agent" => (
            prompts::TOOL_ANSWER_AGENT.into(),
            json!({"request":{"type":"string","description":prompts::TOOL_ANSWER_AGENT_REQUEST},"answer":{"type":"string"},"disposition":{"enum":["continue","wait_for_revision","wait_for_dependency","escalate_to_user"]},"target":{"type":"string","description":prompts::TOOL_ANSWER_AGENT_TARGET},"supersede_receipt":{"type":"string","description":"Receipt from an answered question parked on a rejected revision. Required when replacing that answer."}}),
            vec!["turn", "request", "answer"],
        ),
        "defer_to_user" => (
            prompts::TOOL_DEFER_TO_USER.into(),
            json!({"request":{"type":"string","description":prompts::TOOL_ANSWER_AGENT_REQUEST},"explanation":{"type":"string","description":prompts::TOOL_DEFER_TO_USER_EXPLANATION}}),
            vec!["turn", "request", "explanation"],
        ),
        "decide_approval" => (
            prompts::TOOL_DECIDE_APPROVAL.into(),
            json!({"request":{"type":"string","description":prompts::TOOL_DECIDE_APPROVAL_REQUEST},"choice":{"type":"string","description":prompts::TOOL_DECIDE_APPROVAL_CHOICE},"explanation":{"type":"string","description":prompts::TOOL_DECIDE_APPROVAL_EXPLANATION}}),
            vec!["turn", "request", "choice"],
        ),
        "retry_task" => (
            prompts::TOOL_RETRY_TASK.into(),
            json!({"task":{"type":"string"},"guidance":{"type":"string"}}),
            vec!["turn", "task", "guidance"],
        ),
        "resume_task" => (
            prompts::TOOL_RESUME_TASK.into(),
            json!({"task":{"type":"string"},"round":{"type":"integer","minimum":0},"input_generation":{"type":"integer","minimum":0},"resolution":{"type":"string"}}),
            vec!["turn", "task", "round", "input_generation", "resolution"],
        ),
        "create_session_pr" => (
            prompts::TOOL_CREATE_SESSION_PR.into(),
            json!({}),
            vec!["turn"],
        ),
        "merge_session_with_main" => (
            prompts::TOOL_MERGE_SESSION_WITH_MAIN.into(),
            json!({}),
            vec!["turn"],
        ),
        "request_replan" => (
            prompts::TOOL_REQUEST_REPLAN.into(),
            json!({"reason":{"type":"string","description":prompts::TOOL_REQUEST_REPLAN_REASON},"comment_ids":{"type":"array","items":{"type":"integer"},"description":"IDs of the open execution comments being forwarded."},"audit_ref":{"type":"string","description":"Reference to the rejected audit when forwarding its findings"},"finding_ids":{"type":"array","items":{"type":"integer","minimum":1},"uniqueItems":true,"description":"Finding numbers covered by this request in the referenced audit"}}),
            vec!["turn", "reason"],
        ),
        _ => unreachable!("unknown control tool: {name}"),
    }
}
