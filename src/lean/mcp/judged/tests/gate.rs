use super::*;
use std::collections::HashMap;

fn gate_part() -> Part {
    let files = [("src/a.rs", 3), ("other/c.rs", 1)];
    Part {
        checks: vec!["gate:code-quality".into()],
        gate_files: Some(HashMap::from(
            files.map(|(path, lines)| (path.into(), lines)),
        )),
        ..Part::default()
    }
}

fn unrun(check: &str, note: &str, findings: Vec<Value>) -> Value {
    json!({"name":"report_findings","arguments":{"turn":"current",
        "checks":{check:{"status":"not_run","note":note}},"findings":findings}})
}

fn statuses(part: Part, check: &str) -> Value {
    let shared = shared("code-reviewer:1", Some(part));
    let list = scoped_tool_list(&shared.state.lock().unwrap());
    let tool = list
        .into_iter()
        .find(|tool| tool["name"] == "report_findings");
    tool.unwrap()["inputSchema"]["properties"]["checks"]["properties"][check]["properties"]["status"]
        ["enum"]
        .clone()
}

#[test]
fn only_a_gate_is_offered_and_may_answer_not_run() {
    let offered = statuses(gate_part(), "gate:code-quality");
    assert_eq!(
        offered,
        json!(["failed", "passed", "not_applicable", "not_run"])
    );
    let offered = statuses(part(), "R001");
    assert_eq!(offered, json!(["failed", "passed", "not_applicable"]));
    let shared = shared("code-reviewer:p1", Some(part()));
    let mut call = report("not_run", "passed", vec![]);
    call["arguments"]["checks"]["R001"]["note"] = "no tool".into();
    refused(&shared, &call, "not_run is for gates only");
}

#[test]
fn a_gate_says_why_it_did_not_run_and_may_name_any_file_of_the_commit() {
    let shared = shared("code-reviewer:1", Some(gate_part()));
    refused(
        &shared,
        &unrun("gate:code-quality", " ", vec![]),
        "not_run needs a note",
    );
    let named = finding("gate:code-quality", "src/none.rs", 1, 1);
    let call = json!({"name":"report_findings","arguments":{"turn":"current",
        "checks":{"gate:code-quality":{"status":"failed"}},"findings":[named]}});
    refused(&shared, &call, "not a file of the reviewed commit");
    let named = finding("gate:code-quality", "other/c.rs", 1, 2);
    let call = json!({"name":"report_findings","arguments":{"turn":"current",
        "checks":{"gate:code-quality":{"status":"failed"}},"findings":[named]}});
    refused(&shared, &call, "2 is past the end of other/c.rs, line 1");
    let call = unrun("gate:code-quality", "cargo: command not found", vec![]);
    let result = recorded(&shared, &call);
    assert_eq!(result["checks"][0]["status"], "not_reached");
}
