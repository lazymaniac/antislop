//! A review asked for in chat, which an agent prepared for the screen.

use super::*;
use crate::lean::code_review::Scope;
use crate::lean::store::now_ms;
use crate::lean::tui::InputBuffer;
use crate::lean::tui::planhistory::Browser;
use crate::lean::tui::review::Requested;
use serde_json::Value;
use std::thread;

fn asked(seq: u64, created_ms: i64, scope: Value) -> Value {
    json!({"seq": seq, "kind": "code_review_requested", "created_ms": created_ms,
           "payload": {"scope": scope, "note": "The change of that commit."}})
}

fn commit(seq: u64, created_ms: i64) -> Value {
    asked(seq, created_ms, json!({"commit": "4f1c2ab"}))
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

/// The daemon answers a read of the screen.
fn read(app: &mut App, held: Option<ReviewInfo>) {
    let request = screen(app).next_read();
    app.apply_update(Update::Review {
        conversation: app.active_conversation_key(),
        reply: Reply::Read {
            request,
            result: Ok(held),
        },
    });
}

/// Leaves the session and returns to it, which replays its history.
fn leave_and_return(app: &mut App) {
    let session = app.conversation.clone();
    app.open("another".into());
    app.open(session);
}

/// A request recorded before the session is opened the next time.
fn earlier(app: &mut App) -> Value {
    let request = commit(1, now_ms() - 1);
    thread::sleep(Duration::from_millis(2));
    leave_and_return(app);
    request
}

/// The screen is open on the prepared commit and its check is asked for.
fn assert_prepared(app: &mut App) {
    assert!(app.review_visible());
    assert_eq!(screen(app).form.scope(), Scope::Commit("4f1c2ab".into()));
    assert!(matches!(screen(app).check, ScopeCheck::Checking(_)));
}

#[test]
fn with_an_empty_message_field_the_screen_opens_on_the_prepared_scope() {
    let mut app = test_app();
    app.enter_composer();
    receive(&mut app, vec![commit(1, now_ms())]);
    read(&mut app, None);
    assert_prepared(&mut app);
    assert_eq!(app.notice, None);
}

#[test]
fn a_draft_keeps_the_screen_shut_until_the_command_is_typed() {
    let mut app = test_app();
    app.enter_composer();
    app.input = InputBuffer::with_text("zażółć 👩‍💻");
    receive(&mut app, vec![commit(1, now_ms())]);
    assert!(!app.review_visible());
    assert_eq!(app.input.text, "zażółć 👩‍💻");
    assert!(app.notice.as_deref().unwrap().contains("/code-review"));
    app.input = InputBuffer::with_text("/code-review");
    app.submit();
    read(&mut app, None);
    assert_prepared(&mut app);
}

#[test]
fn another_open_overlay_keeps_the_screen_shut() {
    let mut app = test_app();
    app.plan_history = Some(Browser::new());
    receive(&mut app, vec![commit(1, now_ms())]);
    assert!(!app.review_visible() && app.plan_history.is_some());
    assert!(app.notice.as_deref().unwrap().contains("/code-review"));
    app.plan_history = None;
    app.open_code_review();
    read(&mut app, None);
    assert_prepared(&mut app);
}

#[test]
fn a_prompt_waiting_for_its_answer_keeps_the_keys() {
    let mut app = test_app();
    let approval = json!({
        "seq": 1, "kind": "approval_requested",
        "payload": {"request": "capture", "role": "worker:t1", "provider": "codex",
            "summary": "Run the check", "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]}
    });
    receive(&mut app, vec![approval, commit(2, now_ms())]);
    assert!(!app.review_visible() && app.decision_queue().len() == 1);
    assert!(app.notice.as_deref().unwrap().contains("/code-review"));
}

#[test]
fn a_replayed_request_is_announced_and_does_not_open_the_screen() {
    let mut app = test_app();
    let request = earlier(&mut app);
    receive(&mut app, vec![request]);
    assert!(!app.review_visible());
    assert!(app.notice.as_deref().unwrap().contains("/code-review"));
    app.open_code_review();
    read(&mut app, None);
    assert_prepared(&mut app);
}

#[test]
fn a_request_the_screen_took_is_not_announced_again() {
    let mut app = test_app();
    let request = commit(1, now_ms() - 1);
    receive(&mut app, vec![request.clone()]);
    app.open_code_review();
    app.key(key_press(KeyCode::Esc));
    thread::sleep(Duration::from_millis(2));
    leave_and_return(&mut app);
    app.notice = None;
    receive(&mut app, vec![request]);
    assert!(!app.review_visible());
    assert_eq!(app.notice, None);
}

#[test]
fn a_later_page_that_starts_a_review_withdraws_the_notice() {
    let mut app = test_app();
    let request = earlier(&mut app);
    receive(&mut app, vec![request]);
    let progress = json!({"seq": 2, "kind": "code_review_progress",
                          "payload": {"review": "r", "revision": 1, "state": "running"}});
    receive(&mut app, vec![progress]);
    assert_eq!(app.notice, None);
}

#[test]
fn a_request_fills_the_form_once() {
    let mut app = test_app();
    receive(&mut app, vec![commit(1, now_ms())]);
    read(&mut app, None);
    screen(&mut app).form.turn(false);
    let changed = screen(&mut app).form.scope();
    app.key(key_press(KeyCode::Esc));
    app.open_code_review();
    assert_eq!(screen(&mut app).form.scope(), changed);
}

#[test]
fn a_review_started_since_drops_the_prepared_scope() {
    let mut app = test_app();
    let progress = json!({"seq": 2, "kind": "code_review_progress",
                          "payload": {"review": "r", "revision": 1, "state": "running"}});
    receive(&mut app, vec![commit(1, now_ms()), progress]);
    assert!(!app.review_visible());
    app.open_code_review();
    assert_eq!(screen(&mut app).form.scope(), Scope::Project);
}

#[test]
fn an_accepted_offer_replaces_a_prepared_scope_not_yet_shown() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("draft");
    receive(&mut app, vec![commit(1, now_ms())]);
    app.accept_offered_scope();
    let check = screen(&mut app).check.clone();
    read(&mut app, None);
    assert_eq!(screen(&mut app).form.scope(), Scope::Project);
    assert_eq!(screen(&mut app).check, check);
}

#[test]
fn a_review_held_by_the_session_gives_way_to_the_prepared_scope() {
    let mut app = opened();
    screen(&mut app).held = Held::Review(Box::new(review_info("complete", 0)));
    app.key(key_press(KeyCode::Esc));
    receive(&mut app, vec![commit(1, now_ms())]);
    assert_prepared(&mut app);
    assert!(screen(&mut app).on_scope_step());
}

#[test]
fn a_running_review_stays_on_screen() {
    let mut app = opened();
    screen(&mut app).held = Held::Review(Box::new(review_info("running", 0)));
    app.key(key_press(KeyCode::Esc));
    receive(&mut app, vec![commit(1, now_ms())]);
    assert!(app.review_visible() && !screen(&mut app).on_scope_step());
    assert_eq!(
        screen(&mut app).form.scope(),
        Scope::Commit("4f1c2ab".into())
    );
}

#[test]
fn a_running_review_read_after_the_request_stays_on_screen() {
    let mut app = test_app();
    receive(&mut app, vec![commit(1, now_ms())]);
    read(&mut app, Some(review_info("running", 0)));
    assert!(app.review_visible() && !screen(&mut app).on_scope_step());
    assert_eq!(
        screen(&mut app).form.scope(),
        Scope::Commit("4f1c2ab".into())
    );
    assert_eq!(screen(&mut app).check, ScopeCheck::Unchecked);
}

#[test]
fn a_finished_review_read_after_the_request_gives_way() {
    let mut app = test_app();
    receive(&mut app, vec![commit(1, now_ms())]);
    read(&mut app, Some(review_info("complete", 0)));
    assert_prepared(&mut app);
    assert!(screen(&mut app).on_scope_step());
}

#[test]
fn a_review_read_after_the_request_loads_its_findings_and_checks_the_scope() {
    let mut screen = ReviewScreen::default();
    let requested = Requested {
        seq: 1,
        scope: Scope::Commit("4f1c2ab".into()),
    };
    assert_eq!(screen.adopt(&requested, false), Act::None);
    let request = screen.next_read();
    let result = Ok(Some(review_info("complete", 0)));
    let load = screen.apply(Reply::Read { request, result });
    assert_eq!(load, Act::Load { after: (0, 0) });
    assert!(matches!(screen.follow(), Act::Check { .. }));
    assert!(screen.on_scope_step());
}

#[test]
fn every_kind_of_scope_fills_the_form_as_it_was_named() {
    let scopes = [
        Scope::Project,
        Scope::Paths(vec!["src/a.rs".into()]),
        Scope::Paths(vec!["src/a.rs".into(), "docs".into()]),
        Scope::Symbol("Core".into()),
        Scope::Commit("HEAD~2".into()),
        Scope::Range {
            from: "main".into(),
            to: "feat/zażółć".into(),
        },
        Scope::WorkingDiff,
    ];
    for scope in scopes {
        let mut form = ReviewScreen::default().form;
        form.fill(&scope);
        assert_eq!(form.scope(), scope);
    }
}
