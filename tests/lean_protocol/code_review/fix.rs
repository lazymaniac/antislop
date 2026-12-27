//! Starting a fix through the daemon.

use super::{Screen, start};
use serde_json::{Value, json};

/// Starts the review of `conversation` and marks its first finding while the
/// held command still runs.
fn marked_review(screen: &Screen, conversation: &str) {
    start(screen, conversation);
    screen.wait_for_the_command();
    let finding = screen.findings(conversation, 500)[0]["id"].clone();
    screen.ok(json!({"op":"mark_findings","conversation":conversation,
        "ids":[finding],"marked":true}));
}

/// The rigors chosen for a session, oldest first.
fn rigors(screen: &Screen, conversation: &str) -> Vec<Value> {
    let reply = screen.ok(json!({"op":"events","conversation":conversation,"after":0,"wait_ms":0}));
    let events = reply["events"].as_array().unwrap().iter();
    let chosen = events.filter(|event| event["kind"] == "team_selected");
    chosen
        .map(|event| event["payload"]["team"].clone())
        .collect()
}

fn session_count(screen: &Screen) -> usize {
    let reply = screen.ok(json!({"op":"conversations"}));
    reply.as_array().unwrap().len()
}

#[test]
fn a_repeated_fix_returns_the_session_whose_rigor_can_still_change() {
    let screen = Screen::held();
    let conversation = screen.session();
    marked_review(&screen, &conversation);
    let token = screen.ok(json!({"op":"preview_fix","conversation":conversation}))["token"].clone();
    let before = session_count(&screen);
    let request = json!({"op":"fix_findings","conversation":conversation,"token":token,
        "team":"small-change","operation_id":antislop::id()});

    let first = screen.ok(request.clone());
    assert_eq!(screen.ok(request), first);

    assert_eq!(session_count(&screen), before + 1);
    let session = first["conversation"].as_str().unwrap();
    screen.ok(json!({"op":"select_team","conversation":session,"team":"refactoring"}));
    assert_eq!(rigors(&screen, session), ["small-change", "refactoring"]);
    assert!(rigors(&screen, &conversation).is_empty());
}
