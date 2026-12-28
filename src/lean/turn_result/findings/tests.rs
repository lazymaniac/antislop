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
    let decisions =
        json!({"decisions":[{"finding":"f1","verdict":"rejected","severity":"low","reason":" "}]});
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

#[test]
fn only_a_finding_that_holds_needs_a_severity_and_repeats_another() {
    let decide = |more: Value| {
        let mut decision = json!({"finding":"F2","verdict":"holds","reason":"Read it"});
        let fields = more.as_object().unwrap().clone();
        decision.as_object_mut().unwrap().extend(fields);
        tool_result("confirm_findings", &json!({"decisions":[decision]}))
    };
    let refused = |more: Value| decide(more).unwrap_err().to_string();
    assert!(refused(json!({})).contains("decisions (F2): give the severity"));
    for verdict in ["rejected", "not_checked"] {
        decide(json!({"verdict":verdict})).unwrap();
    }
    let rejected = json!({"severity":"low","verdict":"rejected","same_as":"F1"});
    assert!(refused(rejected).contains("same_as needs verdict holds"));
    let unknown = json!({"severity":"low","verdict":"maybe"});
    assert!(refused(unknown).contains("unknown variant `maybe`"));

    let blank = decide(json!({"severity":"low","same_as":" "})).unwrap();
    let TurnResult::Confirmation { decisions } = &blank else {
        panic!("{blank:?}");
    };
    assert_eq!(decisions[0].same_as, None);
    assert_eq!(TurnResult::decode(&blank.encode().unwrap()), blank);
}

#[test]
fn a_decision_stored_before_the_verdicts_is_still_read() {
    let stored = json!({"type":"confirmation","decisions":[
        {"finding":"F1","holds":true,"reason":"Seen"},
        {"finding":"F2","holds":false,"reason":"Not there"}]});
    let decoded = TurnResult::decode(&stored.to_string());
    let TurnResult::Confirmation { decisions } = decoded else {
        panic!("{decoded:?}");
    };
    let verdicts: Vec<Tested> = decisions.iter().map(|it| it.verdict).collect();
    assert_eq!(verdicts, [Tested::Holds, Tested::Rejected]);
}
