use super::super::tests::{apply_page, assert_no_dispatch, dispatched, replay_app};
use super::*;
use crate::lean::tui::review::{Kind, ScopeCheck};
use crate::lean::tui::tests::{approval_requested, event, frame_text, interview_question_event};
use crate::lean::tui::{NavigationFocus, UpdateReceiver};
use crossterm::event::KeyModifiers;
use serde_json::json;
use std::time::Duration;

mod dock;

/// The chat surface with the offer waiting and the message field focused.
fn offer_app() -> (App, UpdateReceiver) {
    let (mut app, updates) = replay_app();
    let size = json!({"files": 531, "lines": 153_000});
    apply_page(&mut app, vec![event(2, "review_offered", size)]);
    (app, updates)
}

fn press(app: &mut App, code: KeyCode) {
    assert!(app.key(KeyEvent::new(code, KeyModifiers::NONE)));
}

/// The text of the message the message field sends next.
fn sent_text(updates: &UpdateReceiver) -> String {
    loop {
        let update = updates.recv_timeout(Duration::from_secs(3));
        if let Update::SendResult { sent_text, .. } = update.expect("nothing was sent") {
            return sent_text;
        }
    }
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        press(app, KeyCode::Char(character));
    }
}

#[test]
fn review_offer_leaves_typing_alone() {
    for enhanced in [true, false] {
        let (mut app, updates) = offer_app();
        app.enhanced_keyboard = enhanced;
        type_text(&mut app, "1fix the login bug");
        press(&mut app, KeyCode::Enter);
        assert_eq!(sent_text(&updates), "1fix the login bug", "{enhanced}");
        assert_eq!(app.submission(&QueueId::Offer), Submit::Idle);
    }
}

#[test]
fn an_unfocused_offer_claims_no_key_of_an_empty_field() {
    let (mut app, updates) = offer_app();
    for code in [KeyCode::Enter, KeyCode::Down, KeyCode::Up] {
        press(&mut app, code);
    }
    press(&mut app, KeyCode::Char('2'));
    assert_eq!(app.input.text, "2");
    assert_eq!(app.raised_offer_option(), 0);
    assert_eq!(app.submission(&QueueId::Offer), Submit::Idle);
    assert_no_dispatch(&updates);
    // A written draft keeps Tab with the message field.
    press(&mut app, KeyCode::Tab);
    assert!(!app.offer_holds_keys());
}

#[test]
fn an_offer_left_behind_by_a_prompt_takes_no_key() {
    let (mut app, _updates) = offer_app();
    app.navigation.focus = NavigationFocus::Graph;
    apply_page(
        &mut app,
        vec![approval_requested(3, "cli", "user", "Run the check")],
    );
    let resolved = event(4, "approval_resolved", json!({"request": "cli"}));
    apply_page(&mut app, vec![resolved]);
    app.prompt_focus = PromptFocus::Focused;
    assert!(app.offer_is_head());
    assert!(!app.native_input_blocked(), "the offer took the keys");
}

#[test]
fn prompts_that_arrive_after_the_offer_are_ahead_of_it() {
    let (mut app, updates) = offer_app();
    press(&mut app, KeyCode::Tab);
    assert!(app.offer_holds_keys());
    apply_page(
        &mut app,
        vec![
            approval_requested(3, "cli", "user", "Run the check"),
            interview_question_event(4),
        ],
    );
    let ids: Vec<_> = app.decision_queue().into_iter().map(|d| d.id).collect();
    let approval_id = QueueId::Approval("cli".into());
    assert_eq!(ids, [approval_id, QueueId::Question(4), QueueId::Offer]);
    assert!(!app.offer_holds_keys());
    assert_eq!(app.decisions_waiting(), 2);
    assert!(frame_text(&mut app).contains("1 of 2"));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        dispatched(&updates),
        Update::ApprovalResult { .. }
    ));
}

#[test]
fn the_offer_is_counted_as_no_decision_that_waits() {
    let (app, _updates) = offer_app();
    assert_eq!(app.decisions_waiting(), 0);
    assert_eq!(app.newest_prompt_arrival(), None);
}

#[test]
fn escape_takes_the_focus_off_and_answers_nothing() {
    let (mut app, updates) = offer_app();
    press(&mut app, KeyCode::Tab);
    assert!(frame_text(&mut app).contains("enter confirm"));
    press(&mut app, KeyCode::Esc);
    assert!(!app.offer_holds_keys());
    assert!(frame_text(&mut app).contains("enter send"));
    type_text(&mut app, "2");
    assert_eq!(app.input.text, "2");
    assert_no_dispatch(&updates);
}

#[test]
fn typing_and_pasting_take_the_keys_back_from_a_focused_offer() {
    let (mut app, updates) = offer_app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('i'));
    type_text(&mut app, "12");
    assert_eq!(app.input.text, "12");
    app.input.clear();
    press(&mut app, KeyCode::Tab);
    app.paste("fix it");
    assert_eq!(app.input.text, "fix it");
    assert_no_dispatch(&updates);
}

#[test]
fn a_failed_answer_keeps_the_offer_and_shows_the_raw_error() {
    let (mut app, updates) = offer_app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Char('2'));
    press(&mut app, KeyCode::Enter);
    let answer = dispatched(&updates);
    let Update::OfferAnswer { accept, result, .. } = &answer else {
        panic!("no answer was sent");
    };
    assert!(!accept);
    let error = result.clone().unwrap_err();
    app.apply_update(answer);
    assert!(app.offer_holds_keys());
    let status = app.submission(&QueueId::Offer);
    assert_eq!(status.error(), Some(error.as_str()));
    let screen = frame_text(&mut app);
    assert!(
        screen.contains(error.get(..20).unwrap_or(&error)),
        "{screen}"
    );
}

fn accepted(app: &mut App, updates: &UpdateReceiver) -> Update {
    press(app, KeyCode::Tab);
    press(app, KeyCode::Enter);
    press(app, KeyCode::Enter);
    let Update::OfferAnswer {
        conversation,
        operation_id,
        accept: true,
        ..
    } = dispatched(updates)
    else {
        panic!("no acceptance was sent");
    };
    assert_no_dispatch(updates);
    Update::OfferAnswer {
        conversation,
        operation_id,
        accept: true,
        result: Ok(()),
    }
}

#[test]
fn accepting_opens_the_scope_step_for_the_whole_project() {
    for event_first in [false, true] {
        let (mut app, updates) = offer_app();
        let answer = accepted(&mut app, &updates);
        let answered = event(3, "review_offer_answered", json!({"accept": true}));
        if event_first {
            apply_page(&mut app, vec![answered.clone()]);
        }
        app.apply_update(answer);
        apply_page(&mut app, vec![answered]);
        assert!(app.view.review_offer.is_none());
        let screen = app.review.as_ref().expect("the review screen");
        assert!(screen.visible && screen.on_scope_step());
        assert_eq!(screen.form.kind, Kind::Project);
        assert!(matches!(screen.check, ScopeCheck::Checking(_)));
    }
}
