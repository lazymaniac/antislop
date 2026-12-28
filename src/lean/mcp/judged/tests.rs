use super::super::dispatch::{call, dispatch};
use super::super::gateway::Shared;
use super::super::tools::{allowed_tools, scoped_tool_list};
use super::*;
use crate::lean::code_review::PartFile;
use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex};

mod gate;
mod portion;
mod repeats;
mod review_schema;

fn part() -> Part {
    let file = |path: &str, first_line, last_line| PartFile {
        path: path.into(),
        first_line,
        last_line,
    };
    Part {
        checks: vec!["R001".into(), "size:nesting".into()],
        portion_checks: vec!["R001".into(), "size:nesting".into()],
        files: vec![file("src/a.rs", 10, 40), file("src/b.rs", 1, 5)],
        candidates: vec!["F4".into(), "F6".into()],
        known: vec!["F2".into(), "F5".into()],
        gate_files: None,
        no_trifles: false,
    }
}

fn shared(role: &str, review_part: Option<Part>) -> Shared {
    Shared {
        token: "test".into(),
        state: Mutex::new(State {
            role: role.into(),
            expected: Some("current".into()),
            review_part,
            ..State::default()
        }),
        changed: Condvar::new(),
    }
}

fn finding(check: &str, path: &str, line: usize, end_line: usize) -> Value {
    json!({"check":check,"severity":"high","path":path,"line":line,"end_line":end_line,
        "problem":"Leaks","evidence":"Read the loop","suggestion":"Close it"})
}

fn report(first: &str, second: &str, findings: Vec<Value>) -> Value {
    json!({"name":"report_findings","arguments":{"turn":"current",
        "checks":{"R001":{"status":first},"size:nesting":{"status":second}},
        "findings":findings}})
}

fn confirm(ids: &[&str]) -> Value {
    let decisions: Vec<_> = ids
        .iter()
        .map(|id| json!({"finding":id,"verdict":"holds","severity":"high","reason":"Reproduced"}))
        .collect();
    json!({"name":"confirm_findings","arguments":{"turn":"current","decisions":decisions}})
}

/// The refusal must keep the turn open for a correction.
fn refused(shared: &Shared, call: &Value, message: &str) {
    let error = dispatch(shared, call).unwrap_err().to_string();
    assert!(error.contains(message), "{message:?} not in {error:?}");
    let state = shared.state.lock().unwrap();
    assert!(state.finished.is_none() && state.receipt.is_none());
    assert_eq!(state.expected.as_deref(), Some("current"));
}

fn recorded(shared: &Shared, call: &Value) -> Value {
    assert_eq!(dispatch(shared, call).unwrap(), json!({"recorded":true}));
    let state = shared.state.lock().unwrap();
    serde_json::from_str(&state.finished.as_ref().unwrap().text).unwrap()
}

fn schema_of(role: &str, tool: &str) -> Value {
    let list = scoped_tool_list(&shared(role, Some(part())).state.lock().unwrap());
    let found = list.into_iter().find(|entry| entry["name"] == tool);
    found.unwrap()["inputSchema"].clone()
}

#[test]
fn a_check_role_must_report_exactly_the_checks_of_its_part() {
    let gateway = Gateway::start().unwrap();
    gateway.begin("current").unwrap();
    gateway.set_role("code-reviewer:p1").unwrap();
    gateway.set_review_part(part()).unwrap();
    assert_eq!(
        gateway.tool_names(),
        [
            "report_findings",
            "current_turn",
            "read_turn_input",
            "record_evidence"
        ]
    );
    let footer = gateway.completion_footer(None, "current").unwrap();
    assert!(footer.contains("`report_findings`"), "{footer}");
}

#[test]
fn the_report_schema_requires_exactly_the_checks_of_the_part() {
    let schema = schema_of("code-reviewer:p1", "report_findings");
    let checks = &schema["properties"]["checks"];
    assert_eq!(checks["required"], json!(["R001", "size:nesting"]));
    let listed: Vec<_> = checks["properties"].as_object().unwrap().keys().collect();
    assert_eq!(listed, ["R001", "size:nesting"]);
    assert_eq!(checks["additionalProperties"], false);
    assert_eq!(
        checks["properties"]["R001"]["properties"]["status"]["enum"],
        json!(["failed", "passed", "not_applicable"])
    );
    let item = &schema["properties"]["findings"]["items"];
    assert_eq!(
        item["properties"]["check"]["enum"],
        json!(["R001", "size:nesting"])
    );
    assert_eq!(item["required"].as_array().unwrap().len(), 8);
}

#[test]
fn a_confirm_role_must_decide_every_candidate() {
    assert_eq!(
        allowed_tools("code-verifier:p1"),
        [
            "confirm_findings",
            "current_turn",
            "read_turn_input",
            "record_evidence"
        ]
    );
    let decisions = &schema_of("code-verifier:p1", "confirm_findings")["properties"]["decisions"];
    assert_eq!(decisions["minItems"], 2);
    assert_eq!(decisions["maxItems"], 2);
    assert_eq!(
        decisions["items"]["properties"]["finding"]["enum"],
        json!(["F4", "F6"])
    );
}

#[test]
fn missing_unknown_and_unproved_checks_are_refused() {
    let shared = shared("code-reviewer:p1", Some(part()));
    let mut call = report("passed", "passed", vec![]);
    let checks = call["arguments"]["checks"].as_object_mut().unwrap();
    checks.remove("size:nesting");
    refused(&shared, &call, "checks: missing size:nesting");
    call["arguments"]["checks"]["size:nesting"] = json!({"status":"passed"});
    call["arguments"]["checks"]["R999"] = json!({"status":"passed"});
    refused(&shared, &call, "checks.R999: not a check of this part");
    refused(
        &shared,
        &report("failed", "passed", vec![]),
        "checks.R001: failed without a finding",
    );
    refused(
        &shared,
        &report("not_applicable", "passed", vec![]),
        "checks.R001: not_applicable needs a note",
    );
    refused(
        &shared,
        &report("ok", "passed", vec![]),
        "give failed, passed or not_applicable",
    );
}

fn one_finding(entry: Value) -> Value {
    report("failed", "passed", vec![entry])
}

#[test]
fn findings_for_unfailed_or_unknown_checks_are_refused() {
    let shared = shared("code-reviewer:p1", Some(part()));
    refused(
        &shared,
        &one_finding(finding("size:nesting", "src/a.rs", 12, 12)),
        "check size:nesting is not failed",
    );
    refused(
        &shared,
        &one_finding(finding("R999", "src/a.rs", 12, 12)),
        "R999 is not a check of this part",
    );
}

#[test]
fn paths_and_lines_outside_the_part_are_refused() {
    let shared = shared("code-reviewer:p1", Some(part()));
    for (path, line, end_line, message) in [
        ("src/c.rs", 12, 12, "src/c.rs is not a file of this part"),
        ("src/a.rs", 9, 12, "lines 9-12 of src/a.rs are outside"),
        ("src/a.rs", 40, 41, "lines 40-41 of src/a.rs are outside"),
        ("src/a.rs", 20, 19, "end_line not before line"),
    ] {
        let call = one_finding(finding("R001", path, line, end_line));
        refused(&shared, &call, message);
    }
    let call = one_finding(finding("R001", "src/b.rs", 1, 5));
    let result = recorded(&shared, &call);
    assert_eq!(result["type"], "check_report");
    assert_eq!(result["findings"][0]["origin"], "judged");
    assert_eq!(result["findings"][0]["state"], "candidate");
}

#[test]
fn unknown_missing_and_repeated_candidates_are_refused() {
    let shared = shared("code-verifier:p1", Some(part()));
    refused(
        &shared,
        &confirm(&["F4", "F9"]),
        "F9 is not a candidate; decide exactly these: F4, F6",
    );
    refused(&shared, &confirm(&["F4"]), "no decision for F6");
    refused(
        &shared,
        &confirm(&["F4", "F4", "F6"]),
        "F4 has more than one decision",
    );
    let result = recorded(&shared, &confirm(&["F6", "F4"]));
    assert_eq!(result["type"], "confirmation");
    assert_eq!(result["decisions"][0]["finding"], "F6");
}

#[test]
fn a_result_without_a_bound_part_is_refused() {
    let shared = shared("code-verifier:p1", None);
    refused(&shared, &confirm(&[]), "no review part is bound");
}

#[test]
fn a_refused_result_is_recorded_once() {
    let shared = shared("code-reviewer:p1", Some(part()));
    let logged = Arc::new(Mutex::new(Vec::<Value>::new()));
    let copy = logged.clone();
    shared.state.lock().unwrap().protocol_observer = Some(Arc::new(move |event| {
        copy.lock().unwrap().push(event.clone());
        Ok(())
    }));
    let reply = call(&shared, &report("failed", "passed", vec![]));
    assert_eq!(reply["isError"], true, "{reply}");
    let entries = logged.lock().unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["tool"], "report_findings");
    let error = entries[0]["error"].as_str().unwrap();
    assert!(error.contains("failed without a finding"), "{error}");
}

fn every_role() -> [&'static str; 13] {
    [
        "orchestrator",
        "comment-orchestrator",
        "planner",
        "plan-reviewer",
        "auditor",
        "planning-research:x",
        "code-review:x",
        "code-reviewer:x",
        "code-verifier:x",
        "worker:x",
        "reviewer:x",
        "replan-request",
        "anyone-else",
    ]
}
