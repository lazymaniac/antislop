use super::*;
use crate::lean::tui::app::confirm::destructive_keys_confirm::{daemon_app, one_sent};
use crate::lean::tui::tests::{key_press, left_press, terminal_text};
use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

const APPROVALS: KeyCode = KeyCode::Char('A');

fn draw(app: &mut App, width: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal_text(&terminal)
}

fn reply(app: &mut App, mode: ApprovalMode, result: Result<(), String>) {
    let conversation = app.active_conversation_key();
    app.apply_update(Update::ApprovalMode {
        conversation,
        mode,
        result,
    });
}

#[test]
fn each_press_goes_to_the_next_mode_once_the_daemon_took_the_one_before() {
    let (mut app, requests, _directory) = daemon_app();
    for (mode, before, after) in [
        (
            ApprovalMode::Autonomous,
            "A approval: you",
            "A approval: orchestrator",
        ),
        (
            ApprovalMode::Automatic,
            "A approval: orchestrator",
            "A approval: automatic",
        ),
        (
            ApprovalMode::Supervised,
            "A approval: automatic",
            "A approval: you",
        ),
    ] {
        app.key(key_press(APPROVALS));
        app.key(key_press(APPROVALS));
        let request = one_sent(&requests);
        assert_eq!(request["op"], "set_approval_mode");
        assert_eq!(request["mode"], mode.name());
        assert!(draw(&mut app, 140).contains(before), "{mode:?}");
        reply(&mut app, mode, Ok(()));
        assert_eq!(app.notice.as_deref(), Some(mode.explained()));
        assert!(draw(&mut app, 140).contains(after), "{mode:?}");
    }
}

#[test]
fn a_refused_change_keeps_the_mode_and_can_be_tried_again() {
    let (mut app, requests, _directory) = daemon_app();
    for _ in 0..2 {
        app.key(key_press(APPROVALS));
        assert_eq!(one_sent(&requests)["mode"], AUTONOMOUS);
        reply(&mut app, ApprovalMode::Autonomous, Err("observer".into()));
        assert_eq!(app.notice.as_deref(), Some("✗ observer"));
        assert_eq!(app.view.approval_mode, ApprovalMode::Supervised);
    }
}

#[test]
fn a_reply_for_another_session_leaves_the_shown_one_alone() {
    let (mut app, requests, _directory) = daemon_app();
    app.key(key_press(APPROVALS));
    one_sent(&requests);
    let other = app.active_conversation_key();
    app.conversation = "c2".into();
    app.apply_update(Update::ApprovalMode {
        conversation: other,
        mode: ApprovalMode::Autonomous,
        result: Ok(()),
    });
    assert_eq!(app.view.approval_mode, ApprovalMode::Supervised);
    assert!(app.approval_changes.is_empty());
}

#[test]
fn the_mode_of_the_session_can_be_tapped_on_a_phone_and_on_a_desktop() {
    for (mode, short, full) in [
        (ApprovalMode::Supervised, "A: you", "A approval: you"),
        (
            ApprovalMode::Autonomous,
            "A: orch",
            "A approval: orchestrator",
        ),
        (ApprovalMode::Automatic, "A: auto", "A approval: automatic"),
    ] {
        for (width, hint) in [(40, short), (50, short), (80, full), (120, full)] {
            let (mut app, requests, _directory) = daemon_app();
            let payload = json!({"mode": mode.name()});
            app.view
                .apply(&json!({"seq": 1, "kind": "approval_mode_changed", "payload": payload}));
            app.view.idle = false;
            let screen = draw(&mut app, width);
            assert!(screen.contains("space pause"), "{width}: {screen}");
            assert!(screen.contains(hint), "{width}: {screen}");
            let mut hits = app.chrome_keys.iter();
            let hit = hits.find(|(_, code, _)| *code == APPROVALS).unwrap().0;
            app.mouse(left_press(hit.x, hit.y));
            assert_eq!(one_sent(&requests)["mode"], mode.next().name(), "{width}");
        }
    }
}
