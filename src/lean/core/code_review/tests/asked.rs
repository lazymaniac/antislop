//! The review that an orchestrator starts through its tool.

use super::*;
use crate::lean::code_review::PAUSED;
use crate::lean::turn_result::tool_result;
use serde_json::{Value, json};

/// The orchestrator's turn at the first message of the session.
fn asked(fixture: &Fixture) -> String {
    let store = &fixture.core.store;
    let message = store.add_message(&fixture.conversation, "user", "Review it");
    let upto = message.unwrap().seq;
    let turn = store.start_turn(&fixture.conversation, ORCHESTRATOR, "codex", upto, None);
    turn.unwrap().id
}

fn call(fixture: &Fixture, turn: &str, args: &Value) -> Result<Value> {
    let conversation = &fixture.conversation;
    fixture
        .core
        .agent_tool(conversation, ORCHESTRATOR, turn, "start_code_review", args)
}

fn sessions(fixture: &Fixture) -> usize {
    fixture.core.conversations().unwrap().len()
}

fn started(fixture: &Fixture) -> Vec<Value> {
    let events = fixture
        .core
        .store
        .events_since(&fixture.conversation, 0, 1_000);
    let started = events.unwrap().into_iter();
    let started = started.filter(|event| event.kind == "code_review_started");
    started.map(|event| event.payload).collect()
}

#[test]
fn the_first_turn_starts_the_review_with_the_settings_asked_for() {
    let fixture = Fixture::new();
    let turn = asked(&fixture);
    let args = json!({"scope": "project", "looks_for": "security", "reviewers": 2,
                      "low_severity": false, "note": "The whole project."});
    call(&fixture, &turn, &args).unwrap();
    let review = fixture.finished();
    let choices = json!(review.choices);
    let expected = json!({"reviewers": 2, "trifles": false, "topic": "security"});
    assert_eq!((&review.scope, choices), (&Scope::Project, expected));
    let payload = json!({"scope": "project", "note": "The whole project.",
                         "review": review.id, "moved_to": null});
    assert_eq!(started(&fixture), [payload]);
}

#[test]
fn a_session_that_holds_a_review_leaves_the_next_one_to_a_new_session() {
    let fixture = Fixture::new();
    let (held, _) = held_review(&fixture);
    let turn = asked(&fixture);
    let args = json!({"scope": {"paths": ["lib.rs"]}, "note": "One file."});
    call(&fixture, &turn, &args).unwrap();
    assert_eq!(fixture.read().id, held);
    let [event] = &started(&fixture)[..] else {
        panic!("one review was asked for");
    };
    let other = event["moved_to"]["conversation"].as_str().unwrap();
    let review = fixture.core.store.code_review(other).unwrap().unwrap();
    assert_eq!(review.scope, Scope::Paths(vec!["lib.rs".into()]));
    assert_eq!(event["review"], review.id);
    wait_until(|| !fixture.core.activity.review_running(other));
}

#[test]
fn a_paused_session_starts_no_review_anywhere() {
    let fixture = Fixture::new();
    let turn = asked(&fixture);
    let store = &fixture.core.store;
    store.set_paused(&fixture.conversation, true).unwrap();
    let args = json!({"scope": "project", "note": "All of it."});
    let refused = call(&fixture, &turn, &args).unwrap_err();
    assert!(refused.to_string().contains(PAUSED), "{refused}");
    assert_eq!((sessions(&fixture), started(&fixture).len()), (1, 0));
}

#[test]
fn a_repeated_call_starts_no_second_review() {
    let fixture = Fixture::new();
    let turn = asked(&fixture);
    let args = json!({"scope": "project", "note": "All of it."});
    let result = tool_result("start_code_review", &args).unwrap();
    fixture.core.store.save_turn_result(&turn, &result).unwrap();
    call(&fixture, &turn, &args).unwrap();
    let held = fixture.core.store.code_review(&fixture.conversation);
    assert!(held.unwrap().is_none());
    assert_eq!((sessions(&fixture), started(&fixture).len()), (1, 0));
}

#[test]
fn a_setting_that_cannot_be_used_is_named() {
    for (field, value) in [
        ("looks_for", json!("everything that is wrong")),
        ("reviewers", json!(0)),
        ("low_severity", json!("yes")),
    ] {
        let mut args = json!({"scope": "project", "note": "All of it."});
        args[field] = value;
        let refused = tool_result("start_code_review", &args).unwrap_err();
        assert!(refused.to_string().contains(field), "{refused}");
    }
}
