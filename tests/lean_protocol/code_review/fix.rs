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

/// The agents chosen for a session, oldest first.
fn agents(screen: &Screen, conversation: &str) -> Vec<Value> {
    let reply = screen.ok(json!({"op":"events","conversation":conversation,"after":0,"wait_ms":0}));
    let events = reply["events"].as_array().unwrap().iter();
    let chosen = events.filter(|event| event["kind"] == "agents_chosen");
    chosen
        .map(|event| event["payload"]["agents"].clone())
        .collect()
}

fn session_count(screen: &Screen) -> usize {
    let reply = screen.ok(json!({"op":"conversations"}));
    reply.as_array().unwrap().len()
}

#[test]
fn a_repeated_fix_stays_in_the_session_whose_agents_can_still_change() {
    let screen = Screen::held();
    let conversation = screen.session();
    marked_review(&screen, &conversation);
    let token = screen.ok(json!({"op":"preview_fix","conversation":conversation}))["token"].clone();
    let before = session_count(&screen);
    let request = json!({"op":"fix_findings","conversation":conversation,"token":token,
        "agents":["testing"],"operation_id":antislop::id()});

    let first = screen.ok(request.clone());
    assert_eq!(screen.ok(request), first);

    assert_eq!(first["conversation"], conversation);
    assert_eq!(session_count(&screen), before);
    screen.ok(json!({"op":"choose_agents","conversation":conversation,"agents":["options"]}));
    assert_eq!(
        agents(&screen, &conversation),
        [json!(["testing"]), json!(["options"])]
    );
}

#[test]
fn rounds_are_part_of_the_review_until_they_are_ended() {
    let screen = Screen::held();
    let conversation = screen.session();
    start(&screen, &conversation);
    let rounds = || {
        let review = screen.ok(json!({"op":"code_review","conversation":conversation}));
        review["rounds"].clone()
    };
    assert_eq!(rounds(), Value::Null);
    let wanted = json!({"agents":["testing"],"accept_plans":true});

    screen.ok(json!({"op":"pause","conversation":conversation,"paused":true}));
    screen.ok(json!({"op":"set_fix_rounds","conversation":conversation,"rounds":wanted}));
    assert_eq!(rounds(), wanted);

    screen.ok(json!({"op":"set_fix_rounds","conversation":conversation,"rounds":null}));
    assert_eq!(rounds(), Value::Null);
}
