//! A reviewer goes through several lists of checks for the same files, and the
//! user may want no findings of low severity.

use super::*;

/// The first of two lists; R002 is on the other one.
fn first_list() -> Part {
    let mut part = part();
    part.portion_checks = vec!["R001".into(), "R002".into(), "size:nesting".into()];
    part
}

fn without_trifles() -> Part {
    Part {
        no_trifles: true,
        ..part()
    }
}

fn tool_of(role: &str, part: Part) -> Value {
    let list = scoped_tool_list(&shared(role, Some(part)).state.lock().unwrap());
    list[0]["inputSchema"]["properties"].clone()
}

#[test]
fn the_report_tool_is_the_same_for_every_list_of_the_files() {
    let role = "code-reviewer:1";
    let mut second_list = first_list();
    second_list.checks = vec!["R002".into()];
    let tool = tool_of(role, first_list());
    assert_eq!(tool, tool_of(role, second_list));
    let listed = tool["checks"]["properties"].as_object().unwrap().keys();
    assert!(listed.eq(["R001", "R002", "size:nesting"]));
}

#[test]
fn a_report_answers_the_checks_of_its_own_list_only() {
    let shared = shared("code-reviewer:1", Some(first_list()));
    let mut more = report("passed", "passed", vec![]);
    more["arguments"]["checks"]["R002"] = json!({"status":"passed"});
    refused(&shared, &more, "R002");
    recorded(&shared, &report("passed", "passed", vec![]));
}

#[test]
fn low_severity_is_offered_only_to_a_review_that_wants_it() {
    for (role, path) in [
        ("code-reviewer:1", "/findings/items/properties/severity"),
        ("code-verifier:1", "/decisions/items/properties/severity"),
    ] {
        let offers = |part| {
            let tool = tool_of(role, part);
            let severity = tool.pointer(path).unwrap()["enum"].clone();
            severity.as_array().unwrap().contains(&json!("low"))
        };
        assert!(offers(part()) && !offers(without_trifles()), "{role}");
    }
}

#[test]
fn a_finding_of_low_severity_is_refused_where_none_is_wanted() {
    let reviewer = shared("code-reviewer:1", Some(without_trifles()));
    let mut trifle = finding("R001", "src/a.rs", 12, 12);
    trifle["severity"] = "low".into();
    let with_trifle = report("failed", "passed", vec![trifle]);
    refused(&reviewer, &with_trifle, "low");

    let verifier = shared("code-verifier:1", Some(without_trifles()));
    let mut decided = confirm(&["F4", "F6"]);
    decided["arguments"]["decisions"][0]["severity"] = "low".into();
    refused(&verifier, &decided, "low");
}
