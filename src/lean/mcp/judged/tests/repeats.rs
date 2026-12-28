use super::*;

/// F4 and F6 hold, and `finding` repeats `same`.
fn repeated(finding: &str, same: &str) -> Value {
    let mut call = confirm(&["F4", "F6"]);
    let decisions = call["arguments"]["decisions"].as_array_mut().unwrap();
    let decision = decisions.iter_mut().find(|it| it["finding"] == finding);
    decision.unwrap()["same_as"] = json!(same);
    call
}

#[test]
fn a_decision_may_name_only_an_earlier_finding_it_was_told_of() {
    let shared = shared("code-verifier:p1", Some(part()));
    for (finding, same, message) in [
        (
            "F4",
            "F5",
            "same_as must name a finding with a lower number",
        ),
        (
            "F4",
            "F6",
            "same_as must name a finding with a lower number",
        ),
        (
            "F6",
            "F6",
            "same_as must name a finding with a lower number",
        ),
        (
            "F6",
            "F1",
            "F1, which is no candidate and no finding listed",
        ),
        (
            "F6",
            "the first",
            "which is no candidate and no finding listed",
        ),
    ] {
        refused(&shared, &repeated(finding, same), message);
    }
    let result = recorded(&shared, &repeated("F6", "F4"));
    assert_eq!(result["decisions"][1]["same_as"], "F4");
}

#[test]
fn the_schema_offers_the_other_findings_only_when_there_are_some() {
    let same_as = |known: &[&str], candidates: &[&str]| {
        let named = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
        let part = Part {
            known: named(known),
            candidates: named(candidates),
            ..part()
        };
        let shared = shared("code-verifier:p1", Some(part));
        let list = scoped_tool_list(&shared.state.lock().unwrap());
        let tool = list.into_iter().find(|it| it["name"] == "confirm_findings");
        let decision = &tool.unwrap()["inputSchema"]["properties"]["decisions"]["items"];
        decision["properties"]["same_as"]["enum"].clone()
    };
    assert_eq!(same_as(&["F2"], &["F4", "F6"]), json!(["F2", "F4"]));
    assert_eq!(same_as(&[], &["F4", "F6"]), json!(["F4"]));
    assert_eq!(same_as(&[], &["F4"]), Value::Null);
}

#[test]
fn small_findings_of_one_check_in_one_file_come_as_one() {
    let small = |check: &str, path: &str, line: usize| {
        let mut found = finding(check, path, line, line);
        found["severity"] = json!("low");
        found
    };
    let shared = shared("code-reviewer:p1", Some(part()));
    let scattered = vec![small("R001", "src/a.rs", 12), small("R001", "src/a.rs", 20)];
    refused(
        &shared,
        &report("failed", "passed", scattered),
        "R001 has more than one low finding in src/a.rs",
    );
    let apart = vec![
        small("R001", "src/a.rs", 12),
        small("R001", "src/b.rs", 2),
        small("size:nesting", "src/a.rs", 12),
        finding("R001", "src/a.rs", 20, 20),
        finding("R001", "src/a.rs", 30, 30),
    ];
    recorded(&shared, &report("failed", "failed", apart));
}
