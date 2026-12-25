use super::*;
use crate::lean::tui::decision_queue::QueueId;
use crate::lean::tui::{NavigationFocus, Screen, Update, WorkbenchTarget};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn deliver(app: &mut App, events: Vec<Value>) {
    app.apply_update(Update::Events {
        conversation: app.conversation.clone(),
        generation: app.generation,
        events,
        idle: false,
        observer: false,
    });
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        press(app, KeyCode::Char(character));
    }
}

fn app_on_a_check_agent() -> App {
    let mut app = App::test_app();
    deliver(&mut app, started(1, "worker:t1").into());
    deliver(&mut app, started(3, "code-check:7").into());
    app.select_node("code-check:7".into());
    app.open_details("code-check:7".into());
    app
}

fn end_check(app: &mut App, status: &str) {
    deliver(app, vec![finished(5, "code-check:7", status)]);
}

fn drawn(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content.iter();
    cells.map(|cell| cell.symbol()).collect()
}

fn draft(app: &App, role: &str) -> String {
    let key = (app.conversation.clone(), role.to_owned());
    app.agent_drafts.borrow()[&key].input.text.clone()
}

#[test]
fn an_approval_of_a_running_check_agent_can_be_opened_and_answered() {
    let mut app = app_on_a_check_agent();
    let payload = json!({"request": "cli", "role": "code-check:7", "provider": "codex",
        "summary": "Run the check", "decider": "user",
        "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]});
    let approval = event(5, "approval_requested", "code-check:7", payload);
    deliver(&mut app, vec![approval]);
    assert_eq!(app.workbench_terminal_view_role(), "code-check:7");
    let units = work_units::WorkUnits::new(&app.view);
    let unit = units.for_stage("code-check:7").unwrap();
    assert_eq!(unit.approvals_awaiting_user(&app.view).count(), 1);
    app.send_approval_decision("cli".into(), "allow");
    assert!(app.submission(&QueueId::Approval("cli".into())).pending());
}

#[test]
fn the_view_of_an_ended_check_agent_moves_to_the_collected_entry() {
    let mut app = app_on_a_check_agent();
    app.navigation.update_presentation(|presentation| {
        presentation.pinned = true;
        presentation.terminal_owner = Some("code-check:7".into());
    });
    end_check(&mut app, "done");
    let collected = WorkbenchTarget::Agent(CODE_CHECKS.into());
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.navigation.target, collected);
    assert_eq!(app.selected, CODE_CHECKS);
    assert_eq!(app.workbench_terminal_owner(), CODE_CHECKS);
    assert_eq!(app.details.as_ref().unwrap().key, CODE_CHECKS);
    assert_eq!(app.notice, None);
    drawn(&mut app);
    app.sync_native_views();
    assert!(app.native_views.is_empty());
}

#[test]
fn details_left_open_by_a_history_search_follow_an_ended_check_agent() {
    for closed_before_the_end in [true, false] {
        let mut app = app_on_a_check_agent();
        app.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        if closed_before_the_end {
            press(&mut app, KeyCode::Esc);
        }
        end_check(&mut app, "done");
        let collected = WorkbenchTarget::Agent(CODE_CHECKS.into());
        assert_eq!(app.navigation.target, collected);
        assert_eq!(app.details.as_ref().unwrap().key, CODE_CHECKS);
        assert_eq!(app.picker.is_some(), !closed_before_the_end);
        assert_eq!(app.notice, None);
    }
}

#[test]
fn text_typed_for_an_ended_check_agent_stays_in_its_draft() {
    for (opener, modifiers) in [('k', KeyModifiers::CONTROL), ('i', KeyModifiers::NONE)] {
        let mut app = app_on_a_check_agent();
        app.key(KeyEvent::new(KeyCode::Char(opener), modifiers));
        type_text(&mut app, "stop ");
        let focus = app.navigation.focus;
        end_check(&mut app, "done");
        type_text(&mut app, "that");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.navigation.focus, focus);
        assert_eq!(app.input.text, "");
        assert_eq!(draft(&app, "code-check:7"), "stop that");
        let notice = app.notice.as_deref().unwrap();
        assert!(notice.starts_with("code check 7 has ended"), "{notice}");
        let drafts = app.agent_drafts.borrow();
        assert!(drafts.values().all(|composer| !composer.sending));
        assert_eq!(drafts.len(), 1);
    }
}

#[test]
fn the_collected_entry_opens_an_editor_only_for_a_kept_draft() {
    for (opener, modifiers) in [('k', KeyModifiers::CONTROL), ('i', KeyModifiers::NONE)] {
        let mut app = app_on_a_check_agent();
        end_check(&mut app, "done");
        app.key(KeyEvent::new(KeyCode::Char(opener), modifiers));
        assert!(!app.details.as_ref().unwrap().editing);
        assert_eq!(app.notice.as_deref(), Some("code checks takes no messages"));

        let mut app = app_on_a_check_agent();
        press(&mut app, KeyCode::Char('i'));
        type_text(&mut app, "later");
        press(&mut app, KeyCode::Esc);
        end_check(&mut app, "done");
        app.key(KeyEvent::new(KeyCode::Char(opener), modifiers));
        type_text(&mut app, "!");
        assert!(app.details.as_ref().unwrap().editing);
        assert_eq!(draft(&app, "code-check:7"), "later!");
    }
}

#[test]
fn keys_typed_for_an_ended_check_terminal_run_no_shortcut() {
    let mut app = app_on_a_check_agent();
    press(&mut app, KeyCode::Char('t'));
    let sent = app.bind_native_input_for_test();
    end_check(&mut app, "done");
    let screen = drawn(&mut app);
    assert!(screen.contains("ended check agents are collected here"));
    for code in "sql i".chars().map(KeyCode::Char) {
        assert!(app.key(KeyEvent::new(code, KeyModifiers::NONE)), "{code:?}");
    }
    assert!(app.native_focused());
    assert!(!app.details.as_ref().unwrap().editing);
    assert_eq!(app.notice, None);
    assert!(sent.try_recv().is_err());
    app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    assert!(!app.native_focused());
    assert!(!app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
}

#[test]
fn a_terminal_holding_the_keys_keeps_them_when_a_check_agent_ends() {
    for (shown, pinned) in [("worker:t1", "code-check:7"), ("code-check:7", "worker:t1")] {
        let mut app = app_on_a_check_agent();
        app.open_details(shown.into());
        press(&mut app, KeyCode::Char('t'));
        app.navigation.update_presentation(|presentation| {
            presentation.pinned = true;
            presentation.terminal_owner = Some(pinned.into());
        });
        assert!(app.native_focused());
        end_check(&mut app, "done");
        drawn(&mut app);
        assert!(app.native_focused(), "{shown}");
        let owner = app.workbench_terminal_owner();
        assert_eq!(owner, pinned.replace("code-check:7", CODE_CHECKS));
    }
}

#[test]
fn the_canvas_keeps_its_keys_after_a_check_agent_left_with_escape_ends() {
    let mut app = app_on_a_check_agent();
    press(&mut app, KeyCode::Esc);
    end_check(&mut app, "failed");
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert!(app.details.is_none());
    let collected = WorkbenchTarget::Agent(CODE_CHECKS.into());
    assert_eq!(app.navigation.target, collected);
    assert_eq!(app.selected, CODE_CHECKS);
    let arrows = [KeyCode::Left, KeyCode::Up, KeyCode::Right, KeyCode::Down];
    let moved = arrows.into_iter().any(|arrow| {
        press(&mut app, arrow);
        app.selected != CODE_CHECKS
    });
    assert!(moved);
}

#[test]
fn the_workbench_list_keeps_focus_when_its_check_agent_ends() {
    for width in [140, 80] {
        let mut app = app_on_a_check_agent();
        app.terminal_area = Rect::new(0, 0, width, 40);
        app.navigation.focus = NavigationFocus::WorkbenchList;
        app.navigation.update_presentation(|presentation| {
            presentation.focus = NavigationFocus::WorkbenchList;
            presentation.list_requested = width < 90;
        });
        end_check(&mut app, "done");
        let presentation = app.navigation.presentation();
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
        assert_eq!(presentation.focus, NavigationFocus::WorkbenchList);
        assert_eq!(presentation.list_requested, width < 90);
    }
}

#[test]
fn another_agents_view_stays_when_a_check_agent_ends() {
    let mut app = app_on_a_check_agent();
    app.open_details("worker:t1".into());
    end_check(&mut app, "done");
    let worker = WorkbenchTarget::Agent("worker:t1".into());
    assert_eq!(app.navigation.target, worker);
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
}
