//! Who may change a review, and which review a finding belongs to.

use super::{Screen, resolve, start, start_of};
use serde_json::{Value, json};

const HOLDER: Option<&str> = Some("first");
const OBSERVER: Option<&str> = Some("second");

fn assert_observer_reads(screen: &Screen, conversation: &str) -> Value {
    let read = |request| screen.call_as(OBSERVER, request).unwrap();
    let review = read(json!({"op":"code_review","conversation":conversation}));
    assert_eq!(review["state"], "running");
    let page = read(json!({"op":"review_findings","conversation":conversation,"limit":1}));
    let finding = page["findings"][0]["id"].clone();
    read(json!({"op":"review_finding","conversation":conversation,"finding":finding}));
    read(json!({"op":"review_skipped","conversation":conversation}));
    read(json!({"op":"review_files","conversation":conversation}));
    let fix = read(json!({"op":"preview_fix","conversation":conversation}));
    assert_eq!(fix["fixes"], 0);
    assert_eq!(fix["recommendation"], Value::Null);
    assert!(fix["token"].is_string(), "{fix}");
    finding
}

/// The holder's repeated start changes nothing but takes its lease again, which
/// a slow machine may have let lapse.
fn assert_observer_changes_nothing(
    screen: &Screen,
    conversation: &str,
    finding: &Value,
    started: &Value,
) {
    let preview = resolve(screen, OBSERVER, conversation, json!("project"));
    let changes = [
        start_of(conversation, &preview),
        json!({"op":"stop_code_review","conversation":conversation}),
        json!({"op":"continue_code_review","conversation":conversation}),
        json!({"op":"mark_findings","conversation":conversation,"ids":[finding],"marked":true}),
        json!({"op":"fix_findings","conversation":conversation,"token":"t","agents":["testing"]}),
    ];
    for change in changes {
        screen.call_as(HOLDER, started.clone()).unwrap();
        let refused = screen.call_as(OBSERVER, change).unwrap_err();
        assert!(refused.starts_with("observer:"), "{refused}");
    }
    let found = json!({"op":"review_finding","conversation":conversation,"finding":finding});
    assert_eq!(screen.ok(found)["marked"], false);
    assert_eq!(screen.review(conversation)["state"], "running");
}

/// Starts once, however often the same operation arrives, and returns the
/// request that did.
fn start_once(screen: &Screen, conversation: &str) -> Value {
    let preview = resolve(screen, HOLDER, conversation, json!("project"));
    let request = start_of(conversation, &preview);
    let first = screen.call_as(HOLDER, request.clone()).unwrap();
    let retried = screen.call_as(HOLDER, request.clone()).unwrap();
    assert_eq!(first, retried);
    let mut other = request.clone();
    other["operation_id"] = json!(antislop::id());
    let second = screen.call_as(HOLDER, other).unwrap_err();
    assert_eq!(second, "a code review is already running");
    request
}

fn stop_and_continue(screen: &Screen, conversation: &str) {
    let change = |op: &str| {
        let request = json!({"op":op,"conversation":conversation,"operation_id":antislop::id()});
        screen.call_as(HOLDER, request).unwrap()
    };
    change("stop_code_review");
    assert_eq!(screen.ended(conversation)["state"], "stopped");
    screen.release_the_command();
    change("continue_code_review");
    assert_eq!(screen.ended(conversation)["state"], "complete");
}

/// A finding is read and marked only in the session that holds its review.
fn assert_foreign_finding_is_refused(screen: &Screen, finding: &Value) {
    let other = screen.session();
    start(screen, &other);
    screen.ended(&other);
    let refused = screen.refused(json!({"op":"review_finding","conversation":other,
        "finding":finding}));
    assert!(
        refused.contains("is not a finding of this review"),
        "{refused}"
    );
    let refused = screen.refused(json!({"op":"mark_findings","conversation":other,
        "ids":[finding],"marked":true}));
    assert!(
        refused.contains("is not a finding of this review"),
        "{refused}"
    );
}

#[test]
fn only_the_controlling_frontend_changes_a_code_review() {
    let screen = Screen::held();
    let conversation = screen.session();
    let started = start_once(&screen, &conversation);
    screen.wait_for_the_command();

    let finding = assert_observer_reads(&screen, &conversation);
    assert_observer_changes_nothing(&screen, &conversation, &finding, &started);
    stop_and_continue(&screen, &conversation);
    assert_foreign_finding_is_refused(&screen, &finding);
}
