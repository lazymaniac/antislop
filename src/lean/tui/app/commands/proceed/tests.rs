use super::*;
use crate::lean::tui::app::confirm::destructive_keys_confirm::{daemon_app, one_sent};
use crate::lean::tui::tests::{key_press, terminal_text, test_app};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

/// An app whose plan has one task in each of these states, with nothing at work.
fn idle_with(statuses: &[&str]) -> App {
    let mut app = test_app();
    let id = |at: usize| format!("t{at}");
    let tasks: Vec<_> = (0..statuses.len())
        .map(|at| json!({"id": id(at), "title": "Work", "change_kind": "none"}))
        .collect();
    let plan = json!({"seq": 1, "kind": "plan_proposed", "payload": {"plan": "p", "tasks": tasks}});
    app.view.apply(&plan);
    for (at, status) in statuses.iter().enumerate() {
        let payload = json!({"id": id(at), "task": id(at), "status": status, "round": 1});
        app.view
            .apply(&json!({"seq": at + 2, "kind": "task", "payload": payload}));
    }
    app.view.idle = true;
    app
}

fn step(app: &App) -> Option<Command> {
    app.next_step().map(|(command, _)| command)
}

fn turn(app: &mut App, role: &str, kind: &str, status: &str) {
    let seq = app.view.after + 1;
    let payload = json!({"role": role, "status": status, "error": "no CLI"});
    app.view
        .apply(&json!({"seq": seq, "turn_id": "turn", "kind": kind, "payload": payload}));
    app.view.idle = true;
}

#[test]
fn space_does_the_next_step_of_the_session() {
    assert_eq!(step(&test_app()), None);
    for (statuses, expected) in [
        (&["approved", "approved"][..], None),
        (&["proposed"], Some(Command::Plan)),
        (&["approved", "failed"], Some(Command::Resume)),
        (&["cancelled"], Some(Command::Resume)),
        (&["needs_user", "working"], Some(Command::TaskActions)),
    ] {
        let mut app = idle_with(statuses);
        assert_eq!(step(&app), expected, "{statuses:?}");
        app.view.idle = false;
        assert_eq!(step(&app), Some(Command::Pause), "{statuses:?}");
        app.view.paused = true;
        assert_eq!(step(&app), Some(Command::Continue), "{statuses:?}");
    }
}

#[test]
fn a_failed_orchestrator_or_planner_is_restarted_until_it_works_again() {
    for role in [ORCHESTRATOR, "planner"] {
        let (mut app, requests, _directory) = daemon_app();
        turn(&mut app, role, "turn_started", "");
        turn(&mut app, role, "turn_finished", "failed");
        assert_eq!(step(&app), Some(Command::RestartOrchestrator), "{role}");
        app.key(key_press(KeyCode::Char(' ')));
        let request = one_sent(&requests);
        assert_eq!(request["op"], "restart_orchestrator");
        assert!(app.unblock.is_none(), "there is nothing to choose");
        turn(&mut app, role, "turn_started", "");
        turn(&mut app, role, "turn_finished", "done");
        assert_eq!(step(&app), None, "{role}");
    }
}

#[test]
fn the_key_row_names_what_space_does() {
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    for (mut app, hint) in [
        (idle_with(&["failed"]), Some("space resume plan")),
        (idle_with(&["proposed"]), Some("space review plan")),
        (idle_with(&["approved"]), None),
    ] {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let text = terminal_text(&terminal);
        match hint {
            Some(hint) => assert!(text.contains(hint), "{hint}: {text}"),
            None => assert!(!text.contains("space "), "{text}"),
        }
    }
}

#[test]
fn space_opens_the_plan_that_waits_and_tells_when_nothing_does() {
    let mut app = idle_with(&["proposed"]);
    app.key(key_press(KeyCode::Char(' ')));
    assert!(app.plan_view.is_some());
    let mut app = idle_with(&["approved"]);
    app.key(key_press(KeyCode::Char(' ')));
    let notice = app.notice.as_deref();
    assert_eq!(
        notice,
        Some("Nothing is running or stopped. Press i to write.")
    );
    app.key(key_press(KeyCode::Char('R')));
    assert_eq!(app.notice.as_deref(), Some("Space resumes a plan"));
}

#[test]
fn an_action_from_the_palette_takes_a_review_off_the_plan_it_opens() {
    for (statuses, covered) in [(&["proposed"], false), (&["failed"], true)] {
        let mut app = idle_with(statuses);
        app.open_code_review();
        app.key(key_press(KeyCode::Char(':')));
        for letter in "next step".chars() {
            app.key(key_press(KeyCode::Char(letter)));
        }
        app.key(key_press(KeyCode::Enter));
        assert_eq!(app.review_visible(), covered, "{statuses:?}");
    }
}
