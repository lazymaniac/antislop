use super::*;

/// Marking a finding belongs to the user; a new tool must be added here on
/// purpose.
#[test]
fn no_agent_can_mark_findings() {
    let mut names: BTreeSet<&str> = every_role().into_iter().flat_map(allowed_tools).collect();
    names.insert("submit_reframing");
    let known = "answer_agent ask ask_user complete confirm_findings consult_planning \
        create_session_pr current_turn decide_approval defer_to_user finish_turn get_images \
        inspect_plan_witness merge_session_with_main open_code_review preview_plan_revision read_audit \
        read_dependency_result read_evidence read_plan_context read_planning_result \
        read_task_contract read_turn_input record_evidence report_blocker report_findings \
        request_replan resume_task retry_task review revise_plan select submit_plan \
        submit_reframing submit_requirements wait_for_answer";
    assert_eq!(names, known.split_whitespace().collect());
}

fn without_wording(mut schema: Value) -> Value {
    match &mut schema {
        Value::Object(fields) => {
            fields.remove("description");
            for value in fields.values_mut() {
                *value = without_wording(value.take());
            }
        }
        Value::Array(items) => {
            for value in items.iter_mut() {
                *value = without_wording(value.take());
            }
        }
        _ => {}
    }
    schema
}

fn object(properties: Value, required: Value) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn text() -> Value {
    json!({"type":"string"})
}

fn severity() -> Value {
    json!({"enum":["critical","high","medium","low"]})
}

fn list(items: Value) -> Value {
    json!({"type":"array","items":items})
}

fn scenario() -> Value {
    object(
        json!({"scenario":text(),"evidence":text()}),
        json!(["scenario", "evidence"]),
    )
}

fn task_review() -> Value {
    let check = object(
        json!({"status":{"enum":["ok","issue","blocked","n/a"]},"note":text(),"evidence":text()}),
        json!(["status", "note"]),
    );
    let finding = object(
        json!({"reproduction":scenario(),"check":text(),"severity":severity(),"issue":text(),"where":text()}),
        json!(["check", "severity", "issue", "where"]),
    );
    let carried = object(json!({"id":text(),"where":text()}), json!(["id"]));
    object(
        json!({
            "turn":text(),
            "report":text(),
            "checks":{"type":"object","additionalProperties":check},
            "findings":list(finding),
            "carry_findings":list(carried),
            "resolution_evidence":{"type":"object","additionalProperties":scenario()},
            "resolved":list(text())
        }),
        json!(["turn", "report", "checks", "findings"]),
    )
}

#[test]
fn no_agent_can_mark_findings_with_the_task_review_schema_unchanged() {
    for role in every_role() {
        let reviews = allowed_tools(role).contains(&"review");
        let judged = role.starts_with("code-reviewer:") || role.starts_with("code-verifier:");
        assert!(!(reviews && judged), "{role}");
    }
    assert_eq!(
        without_wording(schema_of("reviewer:x", "review")),
        task_review()
    );
}

#[test]
fn no_agent_can_mark_findings_with_the_plain_review_schema_unchanged() {
    let finding = object(
        json!({"severity":severity(),"issue":text(),"where":text()}),
        json!(["severity", "issue", "where"]),
    );
    let expected = object(
        json!({"turn":text(),"report":text(),"findings":list(finding)}),
        json!(["turn", "report", "findings"]),
    );
    for role in ["plan-reviewer", "auditor", "code-review:x"] {
        assert_eq!(
            without_wording(schema_of(role, "review")),
            expected,
            "{role}"
        );
    }
}
