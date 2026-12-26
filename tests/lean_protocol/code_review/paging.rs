//! Reading, marking and stopping a review that runs.

use super::{SPACED_LINES, Screen, resolve, result_of, start};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn assert_preview(screen: &Screen, conversation: &str) {
    let preview = resolve(screen, None, conversation, json!("project"));
    assert_eq!(preview["files"], 2, "{preview}");
    assert_eq!(preview["lines"], SPACED_LINES + 1, "{preview}");
    assert_eq!(preview["base"], Value::Null);
    assert_eq!(preview["checks"]["command"], 1, "{preview}");
    assert!(preview["checks"]["size"].as_u64().unwrap() > 0);
    assert_eq!(preview["switched_off"], json!([]));
    let identity = screen.ok(json!({"op":"identity"}));
    let capabilities = identity["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("code_review_v1")));
}

/// An empty scope starts nothing and no turn.
fn assert_empty_scope_is_refused(screen: &Screen) {
    let conversation = screen.session();
    let empty = [
        (json!({"paths":[]}), "no path is given"),
        (json!("working_diff"), "no file is changed"),
    ];
    for (scope, reason) in empty {
        let request =
            json!({"op":"resolve_review_scope","conversation":conversation,"scope":scope});
        let refused = screen.refused(request);
        assert!(refused.contains(reason), "{refused}");
        let refused = screen.refused(json!({"op":"start_code_review",
            "conversation":conversation,"scope":scope,"commit":"HEAD"}));
        assert_eq!(refused, "check the scope again");
    }
    assert_eq!(screen.review(&conversation), Value::Null);
    let turns = screen.ok(json!({"op":"sessions","conversation":conversation}));
    assert_eq!(turns, json!([]));
}

/// Each finding once, though the size findings share one revision.
fn assert_paged(screen: &Screen, conversation: &str) -> Vec<Value> {
    let rows = screen.findings(conversation, 128);
    let numbers: BTreeSet<u64> = rows
        .iter()
        .map(|row| row["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers.len(), rows.len());
    let mut revisions = BTreeMap::new();
    for row in &rows {
        *revisions.entry(row["revision"].as_u64()).or_insert(0) += 1;
    }
    assert!(
        revisions.values().any(|count| *count > 500),
        "{revisions:?}"
    );
    let capped = screen.ok(json!({"op":"review_findings","conversation":conversation,
        "limit":100_000}));
    assert_eq!(capped["findings"].as_array().unwrap().len(), 500);
    assert_eq!(capped["more"], true);
    rows
}

fn marked(rows: &[Value]) -> BTreeSet<&str> {
    let marked = rows.iter().filter(|row| row["marked"] == true);
    marked.map(|row| row["id"].as_str().unwrap()).collect()
}

fn mark_some<'a>(screen: &Screen, conversation: &str, rows: &'a [Value]) -> BTreeSet<&'a str> {
    let ids: BTreeSet<&str> = rows[..3]
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    screen.ok(json!({"op":"mark_findings","conversation":conversation,"ids":ids,"marked":true}));
    let detail = screen.ok(json!({"op":"review_finding","conversation":conversation,
        "finding":rows[0]["id"]}));
    assert_eq!(detail["marked"], true);
    assert_eq!(detail["path"], rows[0]["path"]);
    assert!(
        !detail["suggestion"].as_str().unwrap().is_empty(),
        "{detail}"
    );
    ids
}

#[test]
fn a_running_code_review_is_read_in_pages_marked_and_stopped() {
    let screen = Screen::held();
    assert_empty_scope_is_refused(&screen);
    let conversation = screen.session();
    assert_eq!(screen.review(&conversation), Value::Null);
    assert_preview(&screen, &conversation);
    let review = start(&screen, &conversation);
    screen.wait_for_the_command();
    let running = screen.review(&conversation);
    assert_eq!(
        (&running["review"], &running["state"]),
        (&json!(review), &json!("running"))
    );
    assert!(running["missing"].as_u64().unwrap() > 0, "{running}");

    let rows = assert_paged(&screen, &conversation);
    let ids = mark_some(&screen, &conversation, &rows);
    screen.ok(json!({"op":"stop_code_review","conversation":conversation}));
    let stopped = screen.ended(&conversation);

    assert_eq!(stopped["state"], "stopped", "{stopped}");
    assert_eq!(stopped["reason"], "stopped by you");
    let command = result_of(&stopped, "command");
    assert_eq!(command["status"], "not_reached", "{command}");
    let note = command["note"].as_str().unwrap();
    assert!(note.contains("stopped by you"), "{note}");
    assert_eq!(marked(&screen.findings(&conversation, 500)), ids);
}
