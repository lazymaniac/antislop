//! A review asked for in chat, which the orchestrator started.

use super::*;
use crate::lean::store::now_ms;
use crate::lean::tui::InputBuffer;
use crate::lean::tui::planhistory::Browser;
use serde_json::Value;
use std::thread;

fn started(created_ms: i64, moved_to: Value) -> Value {
    json!({"seq": 1, "kind": "code_review_started", "created_ms": created_ms,
           "payload": {"scope": {"commit": "4f1c2ab"}, "note": "The change of that commit.",
                       "review": "r", "moved_to": moved_to}})
}

fn started_here() -> Value {
    started(now_ms(), Value::Null)
}

fn started_elsewhere() -> Value {
    started(
        now_ms(),
        json!({"conversation": "new", "project": "/project"}),
    )
}

fn receive(app: &mut App, events: Vec<Value>) {
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events,
        idle: true,
        observer: false,
    });
}

/// The screen stays shut and a notice says how to reach the review.
fn assert_only_announced(app: &App, words: &str) {
    assert!(!app.review_visible());
    let notice = app.notice.as_deref().unwrap_or_default();
    assert!(notice.contains(words), "{notice}");
}

#[test]
fn with_an_empty_message_field_the_screen_opens_on_the_running_review() {
    let mut app = test_app();
    app.enter_composer();
    receive(&mut app, vec![started_here()]);
    read(&mut app, Some(review_info("running", 0)));
    assert!(app.review_visible() && !screen(&mut app).on_scope_step());
    assert_eq!(app.notice, None);
}

#[test]
fn a_draft_keeps_the_screen_shut_until_the_command_is_typed() {
    let mut app = test_app();
    app.enter_composer();
    app.input = InputBuffer::with_text("zażółć 👩‍💻");
    receive(&mut app, vec![started_here()]);
    assert_only_announced(&app, "/review");
    assert_eq!(app.input.text, "zażółć 👩‍💻");
    app.input = InputBuffer::with_text("/review");
    app.submit();
    read(&mut app, Some(review_info("running", 0)));
    assert!(app.review_visible() && !screen(&mut app).on_scope_step());
}

#[test]
fn another_open_overlay_keeps_the_screen_shut() {
    let mut app = test_app();
    app.plan_history = Some(Browser::new());
    receive(&mut app, vec![started_here()]);
    assert_only_announced(&app, "/review");
    assert!(app.plan_history.is_some());
}

#[test]
fn a_prompt_waiting_for_its_answer_keeps_the_keys() {
    let mut app = test_app();
    let approval = json!({
        "seq": 2, "kind": "approval_requested",
        "payload": {"request": "capture", "role": "worker:t1", "provider": "codex",
            "summary": "Run the check", "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]}
    });
    receive(&mut app, vec![started_here(), approval]);
    assert_only_announced(&app, "/review");
    assert_eq!(app.decision_queue().len(), 1);
}

#[test]
fn a_start_from_before_the_session_was_opened_does_nothing() {
    let mut app = test_app();
    let session = app.conversation.clone();
    let event = started(now_ms() - 1, Value::Null);
    thread::sleep(Duration::from_millis(2));
    app.open("another".into());
    app.open(session);
    receive(&mut app, vec![event]);
    assert!(!app.review_visible());
    assert_eq!(app.notice, None);
}

#[test]
fn a_review_in_a_new_session_takes_the_user_there() {
    let mut app = test_app();
    receive(&mut app, vec![started_elsewhere()]);
    assert_eq!(app.conversation, "new");
    assert!(app.review_visible());
    let hint = screen(&mut app).hint.clone();
    assert_eq!(hint.as_deref(), Some("Started in a new session."));
}

#[test]
fn a_draft_keeps_the_user_in_the_session_they_write_in() {
    let mut app = test_app();
    let session = app.conversation.clone();
    app.input = InputBuffer::with_text("draft");
    receive(&mut app, vec![started_elsewhere()]);
    assert_only_announced(&app, "new session");
    assert_eq!(
        (app.conversation, app.input.text),
        (session, "draft".into())
    );
}
