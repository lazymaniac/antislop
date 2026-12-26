//! Clicking the dock's queue head: the first click raises an option, and only
//! a click on the option the dock highlights posts an answer.
use super::*;
use crate::lean::tui::decision_queue::{QueueId, Submit};
use crate::lean::tui::render::direction::Action;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};

fn approvals() -> Vec<Value> {
    vec![
        json!({"seq": 3, "kind": "approval_requested", "payload": {
            "request": "early", "role": "worker:t1", "provider": "codex",
            "summary": "Run the capture check", "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}]}}),
        json!({"seq": 9, "kind": "approval_requested", "payload": {
            "request": "late", "role": "worker:t2", "provider": "codex",
            "summary": "Run the release check", "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}]}}),
    ]
}

fn row_for(app: &App, action: render::direction::Action) -> Rect {
    app.direction_choices
        .iter()
        .find(|(_, painted)| *painted == action)
        .unwrap_or_else(|| panic!("the dock painted no row for {action:?}"))
        .0
}

fn click(app: &mut App, area: Rect, rect: Rect) {
    assert!(
        area.contains(rect.as_position()),
        "the dock painted its row off screen: {rect:?}"
    );
    app.mouse(event::MouseEvent {
        kind: event::MouseEventKind::Down(event::MouseButton::Left),
        column: rect.x + 1,
        row: rect.y,
        modifiers: event::KeyModifiers::NONE,
    });
}

#[test]
fn a_second_confirm_must_not_post_a_second_answer() {
    let mut app = App::test_app();
    for event in approvals() {
        app.view.apply(&event);
    }
    let head = QueueId::Approval("early".into());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();

    let confirm = row_for(&app, Action::Answer(0));
    click(&mut app, area, confirm);
    let Submit::Sending {
        operation_id,
        answer,
        ..
    } = app.submission(&head)
    else {
        panic!("the confirm started a submit");
    };
    assert_eq!(answer, "allow");

    // Nothing has confirmed that first answer, and an approval stays queued
    // until the daemon resolves it, so the dock paints the very same confirm
    // row again: a second click belongs to the answer already on its way.
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();
    let confirm = row_for(&app, Action::Answer(0));
    click(&mut app, area, confirm);
    assert_eq!(
        app.submission(&head),
        Submit::Sending {
            operation_id: operation_id.clone(),
            answer: "allow".into(),
        },
        "a click while an answer is owed kept the operation it is pinned to"
    );

    // The daemon took the answer, but the dialog still waits to resolve, so
    // the row is still painted and still must not ask twice.
    app.apply_update(Update::ApprovalResult {
        conversation: app.active_conversation_key(),
        request: "early".into(),
        operation_id: operation_id.clone(),
        result: Ok(()),
        delivery_uncertain: false,
    });
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();
    let confirm = row_for(&app, Action::Answer(0));
    click(&mut app, area, confirm);
    assert_eq!(
        app.submission(&head),
        Submit::Accepted {
            operation_id,
            answer: "allow".into(),
        },
        "a click after the daemon accepted the answer sent no second one"
    );

    // A different decision still starts its own submit.
    assert_eq!(
        app.submission(&QueueId::Approval("late".into())),
        Submit::Idle,
        "the decision behind the head was never touched"
    );
}

#[test]
fn raising_a_different_option_after_a_failure_posts_the_raised_choice() {
    check_approval_choice_after_refusal(false);
}

#[test]
fn raising_a_different_option_while_sending_posts_it_after_a_failure() {
    check_approval_choice_after_refusal(true);
}

fn check_approval_choice_after_refusal(raise_while_sending: bool) {
    let mut app = App::test_app();
    for event in approvals() {
        app.view.apply(&event);
    }
    let head = QueueId::Approval("early".into());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();

    let confirm = row_for(&app, Action::Answer(0));
    click(&mut app, area, confirm);
    let Submit::Sending {
        operation_id,
        answer,
    } = app.submission(&head)
    else {
        panic!("the confirm started a submit");
    };
    assert_eq!(answer, "allow");

    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();
    if raise_while_sending {
        let raise = row_for(&app, Action::Highlight(1));
        click(&mut app, area, raise);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let confirm = row_for(&app, Action::Answer(1));
        click(&mut app, area, confirm);
        assert_eq!(
            app.submission(&head).operation(),
            Some(operation_id.as_str()),
            "confirming while Allow was sending started another operation"
        );
    }

    app.apply_update(Update::ApprovalResult {
        conversation: app.active_conversation_key(),
        request: "early".into(),
        operation_id,
        result: Err("the daemon refused the answer".into()),
        delivery_uncertain: false,
    });
    assert_eq!(
        app.submission(&head).error(),
        Some("the daemon refused the answer"),
        "the failure the dock has to show did not reach it"
    );

    if !raise_while_sending {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let raise = row_for(&app, Action::Highlight(1));
        click(&mut app, area, raise);
    }
    assert!(
        !matches!(app.submission(&head), Submit::Sending { .. }),
        "raising an option with a click is not a send"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();
    let screen = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(
        screen.contains("> 2. Deny"),
        "the click did not move the highlight the dock paints: {screen:?}"
    );

    // The row in front of the user is the confirm for Deny, so Deny is what
    // has to go out: the answer that failed belonged to Allow.
    let confirm = row_for(&app, Action::Answer(1));
    click(&mut app, area, confirm);
    let retry = app.submission(&head);
    let Submit::Sending { answer, .. } = &retry else {
        panic!("the confirm of the raised option posted nothing");
    };
    assert_eq!(
        answer, "deny",
        "the dock highlighted Deny but the click posted the answer that failed"
    );
    click(&mut app, area, confirm);
    assert_eq!(app.submission(&head), retry);
}

#[test]
fn first_click_raises_a_queued_option_and_the_second_confirms() {
    let mut app = App::test_app();
    for event in approvals() {
        app.view.apply(&event);
    }
    let head = QueueId::Approval("early".into());
    // Two decisions wait, so the dock shows the earlier one and says so.
    assert_eq!(app.decision_queue().len(), 2);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();

    // "Deny" is not the highlighted option, so its row raises it and posts
    // nothing: no operation, no submit state.
    let raise = row_for(&app, Action::Highlight(1));
    click(&mut app, area, raise);
    assert_eq!(app.submission(&head), Submit::Idle, "a raise posts nothing");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = terminal.get_frame().area();
    let screen = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(
        screen.contains("> 2. Deny"),
        "the raised option becomes the highlighted one: {screen:?}"
    );

    // The same row now carries the confirm, and confirming sends that choice.
    let confirm = row_for(&app, Action::Answer(1));
    click(&mut app, area, confirm);
    let Submit::Sending { answer, .. } = app.submission(&head) else {
        panic!("the second click started a submit");
    };
    assert_eq!(answer, "deny", "the confirm posts the option it raised");
    // The decision behind the head is untouched and still waits its turn.
    assert_eq!(
        app.submission(&QueueId::Approval("late".into())),
        Submit::Idle
    );
}
