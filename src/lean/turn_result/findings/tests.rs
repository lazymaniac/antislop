use super::super::tool_result;
use super::*;
use serde_json::json;

fn reported(problem: &str) -> Value {
    json!({"checks":{"R001":{"status":"failed"},"R002":{"status":"not_applicable","note":" no loop "}},
        "findings":[{"check":"R001","severity":"medium","path":"a.rs","line":3,"end_line":4,
            "problem":problem,"evidence":"Ran it","suggestion":""}]})
}

#[test]
fn a_check_report_becomes_judged_candidates_and_survives_storage() {
    let result = tool_result("report_findings", &reported("Leaks")).unwrap();
    let TurnResult::CheckReport { checks, findings } = &result else {
        panic!("{result:?}");
    };
    assert_eq!(checks[0].status, CheckStatus::Failed);
    assert_eq!(checks[1].status, CheckStatus::NotApplicable);
    assert_eq!(checks[1].note, "no loop");
    assert_eq!(findings[0].origin, Origin::Judged);
    assert_eq!(findings[0].state, FindingState::Candidate);
    assert_eq!(findings[0].end_line, Some(4));
    assert_eq!(TurnResult::decode(&result.encode().unwrap()), result);
}

#[test]
fn malformed_reports_and_decisions_say_what_to_fix() {
    let message = |tool: &str, args: &Value| tool_result(tool, args).unwrap_err().to_string();
    let blank = message("report_findings", &reported(" "));
    assert!(
        blank.contains("problem and evidence are required"),
        "{blank}"
    );
    let empty = message("report_findings", &json!({}));
    assert!(empty.contains("checks: expected an object"), "{empty}");
    let decisions = json!({"decisions":[{"finding":"f1","holds":false,"reason":" "}]});
    let reason = message("confirm_findings", &decisions);
    assert!(
        reason.contains("decisions (f1): give the reason"),
        "{reason}"
    );
}

#[test]
fn a_check_entry_with_a_wrong_type_or_unknown_key_is_refused() {
    for (entry, message) in [
        (json!({"status":"passed","note":5}), "expected a string"),
        (json!({"status":"failed","note":null}), "expected a string"),
        (
            json!({"status":"passed","nope":"x"}),
            "unknown field `nope`",
        ),
        (json!("passed"), "invalid type"),
    ] {
        let args = json!({"checks":{"R001":entry},"findings":[]});
        let error = tool_result("report_findings", &args)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("checks.R001: ") && error.contains(message),
            "{error}"
        );
    }
}
