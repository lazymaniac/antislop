//! What a start takes from the preview, and the skipped files.

use super::{Screen, resolve, start_of};
use serde_json::{Value, json};
use std::fs;
use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt;

/// Takes the file from the daemon; false for root, whom that does not stop.
fn lock(screen: &Screen) -> bool {
    let path = screen.project.join("src/locked.rs");
    fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
    File::open(path).is_err()
}

fn skipped(screen: &Screen, conversation: &str, after: &str, limit: usize) -> Value {
    screen.ok(json!({"op":"review_skipped","conversation":conversation,
        "after_path":after,"limit":limit}))
}

/// The two skipped files, one page each.
fn assert_skipped(screen: &Screen, conversation: &str, preview: &Value) {
    let first = skipped(screen, conversation, "", 1);
    assert_eq!(first["more"], true, "{first}");
    assert_eq!(first["skipped"][0]["path"], "src/image.bin");
    assert_eq!(first["skipped"][0]["unreadable"], false);
    let second = skipped(screen, conversation, "src/image.bin", 1);
    assert_eq!(second["more"], false, "{second}");
    assert_eq!(second["skipped"][0]["path"], "src/locked.rs");
    assert_eq!(second["skipped"][0]["unreadable"], true);
    let reason = second["skipped"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("Permission denied"), "{reason}");
    let shown = preview["skipped"].as_array().unwrap();
    assert!(shown.contains(&second["skipped"][0]), "{preview}");
    let review = screen.review(conversation);
    assert_eq!(
        (&review["skipped"], &review["unreadable"]),
        (&json!(2), &json!(1))
    );
}

/// The one reviewed file; an unreadable and a skipped one are in no row.
fn assert_files(screen: &Screen, conversation: &str) {
    let found = screen.ok(json!({"op":"review_files","conversation":conversation}));
    assert_eq!(found["files"].as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found["files"][0]["path"], "src/spaces.rs");
    assert_eq!(found["more"], false);
    let checks = screen.ok(json!({"op":"review_files","conversation":conversation,
        "path":"src/spaces.rs","text":"trailing spaces"}));
    assert_eq!(
        checks["checks"][0]["check"], "size:trailing_spaces",
        "{checks}"
    );
    assert_eq!(checks["checks"].as_array().unwrap().len(), 1, "{checks}");
}

fn assert_nothing_starts(screen: &Screen, request: Value, conversation: &str) {
    assert_eq!(screen.refused(request), "check the scope again");
    assert_eq!(screen.review(conversation), Value::Null);
    let turns = screen.ok(json!({"op":"sessions","conversation":conversation}));
    assert_eq!(turns, json!([]));
}

#[test]
fn without_git_only_the_session_that_previewed_can_start() {
    let screen = Screen::opened(|_| "true".into(), false);
    let (previewed, other) = (screen.session(), screen.session());
    let preview = resolve(&screen, None, &previewed, json!("project"));
    // There is no history to count what is not committed against.
    assert!(preview["uncommitted"].is_null() && preview["new"].is_null());
    assert_nothing_starts(&screen, start_of(&other, &preview), &other);
    screen.ok(start_of(&previewed, &preview));
    screen.ended(&previewed);
}

#[test]
fn a_code_review_starts_only_from_the_preview_and_keeps_its_unreadable_files() {
    let mut screen = Screen::new(|_| "true".into());
    if !lock(&screen) {
        return;
    }
    let (previewed, started) = (screen.session(), screen.session());
    let preview = resolve(&screen, None, &previewed, json!("project"));
    let other_commit = json!({"op":"start_code_review","conversation":started,
        "scope":"project","commit":"0000000"});
    assert_nothing_starts(&screen, other_commit, &started);
    let mut other_scope = start_of(&started, &preview);
    other_scope["scope"] = json!({"paths":["src"]});
    assert_nothing_starts(&screen, other_scope, &started);

    screen.ok(start_of(&started, &preview));
    screen.ended(&started);
    assert_skipped(&screen, &started, &preview);
    assert_files(&screen, &started);
    screen.restart();

    assert_skipped(&screen, &started, &preview);
    let later = screen.session();
    assert_nothing_starts(&screen, start_of(&later, &preview), &later);
}

#[test]
fn a_security_review_is_previewed_and_started_with_its_topic() {
    let screen = Screen::held();
    let conversation = screen.session();
    let preview = screen.ok(
        json!({"op":"resolve_review_scope","conversation":conversation,
        "scope":"project","topic":"security"}),
    );
    assert_eq!(preview["topic"], "security");
    let checks = &preview["checks"];
    assert_eq!(
        (&checks["security"], &checks["gate"]),
        (&json!(14), &json!(1))
    );
    for other in ["size", "command", "hygiene", "dependency"] {
        assert_eq!(checks[other], 0, "{other}");
    }

    let mut start = start_of(&conversation, &preview);
    start["choices"] = json!({"reviewers":1,"trifles":true,"topic":"security"});
    screen.ok(start);
    assert_eq!(screen.review(&conversation)["choices"]["topic"], "security");

    // What it looks for is settled; the rest may still change.
    screen.ok(
        json!({"op":"choose_for_code_review","conversation":conversation,
        "operation_id":antislop::id(),"choices":{"reviewers":2,"trifles":true}}),
    );
    let choices = &screen.review(&conversation)["choices"];
    assert_eq!(
        *choices,
        json!({"reviewers":2,"trifles":true,"topic":"security"})
    );
}

/// Every offered value is a scope that the preview takes.
#[test]
fn a_scope_is_chosen_from_what_the_daemon_lists() {
    let screen = Screen::held();
    let conversation = screen.session();
    let listed = |offered: &str| -> Vec<Value> {
        let found = screen.ok(json!({"op":"suggest_review_scopes",
            "conversation":conversation,"offered":offered}));
        assert_eq!(found["more"], false, "{found}");
        found["entries"].as_array().unwrap().clone()
    };
    let paths = listed("paths");
    let directory = paths.iter().find(|entry| entry["value"] == "src/").unwrap();
    assert!(directory["note"].as_str().unwrap().contains("file"));
    let commit = &listed("commits")[0];
    assert!(commit["note"].as_str().unwrap().starts_with("sources"));
    let revisions = listed("revisions");
    assert_eq!(revisions[0]["value"], "HEAD");
    let named = |name: &str| revisions.iter().any(|entry| entry["value"] == name);
    assert!(named("main"), "{revisions:?}");

    for scope in [
        json!({"paths":[directory["value"]]}),
        json!({"symbol":listed("symbols")[0]["value"]}),
        json!({"commit":commit["value"]}),
    ] {
        let preview = resolve(&screen, None, &conversation, scope.clone());
        assert_ne!(preview["files"], 0, "{scope}");
    }
}
