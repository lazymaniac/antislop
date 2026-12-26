use super::*;

#[test]
fn picker_backspace_removes_one_grapheme_and_keeps_chat_draft_isolated() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.input.insert_str("chat draft");
    let mut picker = Picker::new(Kind::Commands);
    picker.query = "find 👩‍💻".into();
    app.picker = Some(picker);

    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));

    assert_eq!(app.picker.as_ref().unwrap().query, "find ");
    assert_eq!(app.input.text, "chat draft");
}

#[test]
fn help_key_ownership_preserves_picker_query_and_chat_draft() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.input.insert_str("unsent");
    app.picker = Some(Picker::new(Kind::Commands));
    app.picker.as_mut().unwrap().query = "plan".into();
    app.show_help(Help::Chat);

    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));

    assert_eq!(app.input.text, "unsent");
    assert_eq!(app.picker.as_ref().unwrap().query, "plan");
    assert_eq!(app.help, Some(Help::Chat));
}

#[test]
fn recommendation_notice_preserves_focus_and_explicit_picker_preselects_rigor() {
    use super::super::{App, InputBuffer, Update};
    use crate::lean::tasks::Team;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    let mut app = App::test_app();
    app.input = InputBuffer::with_text("Unsent 👩‍💻 draft");
    let mut search = Picker::new(Kind::History);
    search.query = "saved query".into();
    app.picker = Some(search);
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        idle: false,
        observer: false,
        events: vec![json!({"seq":1,"kind":"team_selected","payload":{
            "team":"security-fix","reason":"Security-sensitive change", "origin":"planner"
        }})],
    });
    assert_eq!(app.picker.as_ref().unwrap().query, "saved query");
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.sync_rigor_recommendation();
    assert!(app.picker.is_none());
    app.run_workflow(Command::OpenRigorPicker);
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(picker.kind, Kind::Rigor);
    assert_eq!(
        picker.items(&app.view)[picker.selected].1,
        Action::Run(Command::SelectTeam(Team::SecurityFix))
    );
    assert_eq!(
        picker.recommendation.as_ref().unwrap().1,
        "Security-sensitive change"
    );
    for (width, height) in [(80, 24), (30, 12), (12, 5)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        if width == 80 {
            let screen = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(screen.contains("Orchestrator recommends: security-fix"));
            assert!(screen.contains("Security-sensitive change"));
            assert!(screen.contains("small-change"));
        }
    }
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(
        picker.items(&app.view)[picker.selected].1,
        Action::Run(Command::SelectTeam(Team::CodeReview))
    );
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(
        picker.items(&app.view)[picker.selected].1,
        Action::Run(Command::SelectTeam(Team::NoQualityGates))
    );
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(
        picker.items(&app.view)[picker.selected].1,
        Action::Run(Command::SelectTeam(Team::Research))
    );
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.sync_rigor_recommendation();
    assert!(
        app.picker.is_none(),
        "a redrawn plan does not reopen the recommendation"
    );
    assert_eq!(app.input.text, "Unsent 👩‍💻 draft");
}

#[test]
fn user_team_selection_does_not_open_a_recommendation() {
    use super::super::App;
    use serde_json::json;
    let mut app = App::test_app();
    app.view
        .apply(&json!({"seq":1,"kind":"team_selected","payload":{
            "team":"small-change","reason":"User selection", "origin":"user"
        }}));
    app.sync_rigor_recommendation();
    assert!(app.picker.is_none());
}

#[test]
fn recommendation_enter_sends_confirmation_or_an_alternative_rigor() {
    use super::super::{App, InputBuffer};
    use crate::lean::{
        daemon::{Client, socket},
        tasks::Team,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;

    for (alternative, by_mouse) in [(false, false), (true, false), (false, true), (true, true)] {
        let directory = tempfile::tempdir().unwrap();
        let listener = std::os::unix::net::UnixListener::bind(socket(directory.path())).unwrap();
        let (requests, received) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let request: serde_json::Value = crate::transport::read(&mut reader).unwrap().unwrap();
            requests.send(request).unwrap();
            crate::transport::write(reader.get_mut(), &json!({"data":{},"error":null})).unwrap();
        });
        let mut app = App::test_app();
        app.client = Client::at(directory.path());
        app.input = InputBuffer::with_text("Preserved draft 👩‍💻");
        app.view.team = Some(Team::SmallChange);
        app.view.team_recommended = true;
        app.sync_rigor_recommendation();
        assert!(app.picker.is_none());
        app.run_workflow(Command::OpenRigorPicker);
        if by_mouse {
            // The recommendation headers sit above the clicked row.
            click_label(
                &mut app,
                if alternative {
                    "feature "
                } else {
                    "small-change "
                },
            );
        } else if alternative {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        if !by_mouse {
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        }
        let request = received
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        let request = &request["request"];
        assert_eq!(request["op"], "select_team");
        assert_eq!(
            request["team"],
            if alternative {
                "feature"
            } else {
                "small-change"
            }
        );
        assert_eq!(request["conversation"], app.conversation);
        assert!(app.picker.is_none());
        assert_eq!(app.input.text, "Preserved draft 👩‍💻");
        server.join().unwrap();
    }
}

#[test]
fn plan_review_opens_regime_picker_and_keeps_plan_review_open_after_selection() {
    use super::super::App;
    use crate::lean::{
        daemon::{Client, socket},
        tasks::Team,
        tui::{PlanView, palette::Kind},
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket(directory.path())).unwrap();
    let (requests, received) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let request: serde_json::Value = crate::transport::read(&mut reader).unwrap().unwrap();
        requests.send(request).unwrap();
        crate::transport::write(reader.get_mut(), &json!({"data":{},"error":null})).unwrap();
    });

    let mut app = App::test_app();
    app.client = Client::at(directory.path());
    app.view.plan = Some("p1".into());
    app.view.plan_doc = "# Plan\nbody".into();
    app.view.team = Some(Team::Feature);
    app.plan_view = Some(PlanView::new("p1".into()));

    app.key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::NONE));
    assert_eq!(
        app.picker.as_ref().map(|picker| picker.kind),
        Some(Kind::Rigor)
    );
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let request = received
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap();
    assert_eq!(request["request"]["op"], "select_team");
    assert_eq!(request["request"]["team"], "small-change");
    assert!(app.picker.is_none());
    assert!(
        app.plan_view.is_some(),
        "plan review stays open after picking a regime"
    );
    server.join().unwrap();
}

#[test]
fn plan_review_removes_selected_task_via_retire_confirmation_and_keeps_plan_review_open() {
    use super::super::App;
    use crate::lean::{
        daemon::{Client, socket},
        tui::{PlanView, view::TaskRow},
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket(directory.path())).unwrap();
    let (requests, received) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let request: serde_json::Value = crate::transport::read(&mut reader).unwrap().unwrap();
        requests.send(request).unwrap();
        crate::transport::write(
            reader.get_mut(),
            &json!({"data":{"status":"applied","revision":1},"error":null}),
        )
        .unwrap();
    });

    let mut app = App::test_app();
    app.client = Client::at(directory.path());
    app.view.plan = Some("p1".into());
    app.view.plan_doc = "# Plan\nbody".into();
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "Task 1".into(),
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Task 2".into(),
            depends_on: vec!["t1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
    ];
    let mut plan_view = PlanView::new("p1".into());
    plan_view.graph_focused = true;
    plan_view.graph_selected = 1;
    app.plan_view = Some(plan_view);

    app.key(KeyEvent::new(KeyCode::Char('D'), KeyModifiers::NONE));
    assert!(
        app.flow_editor.is_some(),
        "D in plan review opens the retire confirmation dialog"
    );
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let request = received
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap();
    assert_eq!(request["request"]["op"], "revise_plan");
    assert_eq!(request["request"]["revision"]["retire"], json!(["t2"]));
    assert!(
        app.plan_view.is_some(),
        "plan review stays open while removing a task"
    );
    server.join().unwrap();
}

fn conversation_picker_with(count: usize) -> Picker {
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations = (0..count)
        .map(|index| ConversationItem {
            id: format!("session-{index}"),
            project: "project".into(),
            title: format!("Session {index}"),
        })
        .collect();
    picker
}

fn selected(app: &super::super::App) -> usize {
    app.picker.as_ref().unwrap().selected
}

#[test]
fn picker_navigation_wraps_arrows_and_pages_modulo_filtered_count() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.picker = Some(conversation_picker_with(12));
    assert_eq!(selected(&app), 0);
    // First Up wraps to last, last Down wraps to first.
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(selected(&app), 11);
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    // Pages keep step 8, modulo the filtered count (12).
    app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(selected(&app), 8);
    app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(selected(&app), 4);
    app.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    assert_eq!(selected(&app), 8);
    app.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    app.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    assert_eq!(selected(&app), 4);
    // Home / End select the endpoints.
    app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    assert_eq!(selected(&app), 11);
    app.key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    // A filtered subset wraps modulo its own (smaller) length.
    app.picker.as_mut().unwrap().query = "Session 2".into();
    assert_eq!(app.picker.as_ref().unwrap().items(&app.view).len(), 1);
    app.picker.as_mut().unwrap().selected = 0;
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    app.picker.as_mut().unwrap().query.clear();
}

#[test]
fn picker_navigation_clamps_stale_selection_without_redraw() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    // Stale oversized selection clamps to last, then wraps.
    app.picker = Some(conversation_picker_with(12));
    app.picker.as_mut().unwrap().selected = 999;
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    app.picker.as_mut().unwrap().selected = 999;
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(selected(&app), 10);
    app.picker.as_mut().unwrap().selected = 999;
    app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(selected(&app), 7);
    app.picker.as_mut().unwrap().selected = 999;
    app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    assert_eq!(selected(&app), 11);
    // Single-item list always stays at zero.
    app.picker = Some(conversation_picker_with(1));
    app.picker.as_mut().unwrap().selected = 42;
    for code in [
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::PageDown,
        KeyCode::PageUp,
        KeyCode::End,
    ] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(selected(&app), 0, "{code:?} on single-item picker");
    }
    // Empty list always selects zero and never panics.
    app.picker = Some(Picker::new(Kind::History));
    app.picker.as_mut().unwrap().selected = 7;
    for code in [
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::PageDown,
        KeyCode::PageUp,
        KeyCode::Home,
        KeyCode::End,
    ] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(selected(&app), 0, "{code:?} on empty picker");
    }
}

#[test]
fn picker_query_edits_reset_selection_and_preserve_chat_draft() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.input.insert_str("chat draft");
    // Typing resets the selection.
    app.picker = Some(Picker::new(Kind::Commands));
    app.picker.as_mut().unwrap().selected = 3;
    app.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    assert_eq!(app.picker.as_ref().unwrap().query, "a");
    assert_eq!(selected(&app), 0);
    assert_eq!(app.input.text, "chat draft");
    // Backspace removes a combining grapheme (e + combining acute) as one
    // unit and resets the selection.
    app.picker.as_mut().unwrap().query = "find e\u{0301}".into();
    app.picker.as_mut().unwrap().selected = 2;
    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(app.picker.as_ref().unwrap().query, "find ");
    assert_eq!(selected(&app), 0);
    assert_eq!(app.input.text, "chat draft");
    // Backspace also removes a ZWJ grapheme as one unit.
    app.picker.as_mut().unwrap().query = "find 👩\u{200d}💻".into();
    app.picker.as_mut().unwrap().selected = 2;
    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(app.picker.as_ref().unwrap().query, "find ");
    assert_eq!(selected(&app), 0);
    assert_eq!(app.input.text, "chat draft");
    // Paste appends to the query and resets the selection.
    app.picker.as_mut().unwrap().query.clear();
    app.picker.as_mut().unwrap().selected = 5;
    app.paste("rigor feature");
    assert_eq!(app.picker.as_ref().unwrap().query, "rigor feature");
    assert_eq!(selected(&app), 0);
    assert_eq!(app.input.text, "chat draft");
}

#[test]
fn picker_refresh_keeps_selected_conversation_or_clamps() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let item = |index: usize| ConversationItem {
        id: format!("session-{index}"),
        project: "project".into(),
        title: format!("Session {index}"),
    };
    let mut app = App::test_app();
    app.picker = Some(conversation_picker_with(3));
    app.picker.as_mut().unwrap().selected = 1;
    // Refresh keeping the selected action: selection follows it.
    app.picker
        .as_mut()
        .unwrap()
        .set_conversations(vec![item(1), item(2), item(3)], &app.view);
    assert_eq!(selected(&app), 0);
    assert_eq!(
        app.picker.as_ref().unwrap().items(&app.view)[selected(&app)].1,
        Action::SwitchConversation {
            id: "session-1".into(),
            project: "project".into()
        }
    );
    // Refresh removing it clamps to a valid entry.
    app.picker
        .as_mut()
        .unwrap()
        .set_conversations(vec![item(2), item(3)], &app.view);
    assert_eq!(selected(&app), 0);
    assert!(selected(&app) < app.picker.as_ref().unwrap().items(&app.view).len());
    // A stale oversized selection clamps on refresh too.
    app.picker.as_mut().unwrap().selected = 99;
    app.picker
        .as_mut()
        .unwrap()
        .set_conversations(vec![item(2), item(3)], &app.view);
    assert_eq!(selected(&app), 1);
    // Refresh to empty selects zero; movement and Enter stay safe.
    app.picker
        .as_mut()
        .unwrap()
        .set_conversations(Vec::new(), &app.view);
    assert_eq!(selected(&app), 0);
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(selected(&app), 0);
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.picker.is_none());
}

#[test]
fn picker_enter_guards_stale_index_and_keeps_the_draft() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.input.insert_str("draft");
    // Stale Enter closes without dispatching.
    app.picker = Some(Picker::new(Kind::Commands));
    app.picker.as_mut().unwrap().selected = 999;
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.input.text, "draft");
    // Esc closes and preserves the draft.
    app.picker = Some(Picker::new(Kind::Commands));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.input.text, "draft");
}

#[test]
fn picker_delete_confirmation_consumes_navigation_until_y_n_or_esc() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.conversation = "current-session".into();
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations.extend([
        ConversationItem {
            id: "current-session".into(),
            project: app.project.clone(),
            title: "Current work".into(),
        },
        ConversationItem {
            id: "other-session".into(),
            project: app.project.clone(),
            title: "Other session".into(),
        },
    ]);
    app.picker = Some(picker);
    app.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
    assert!(app.picker.as_ref().unwrap().confirm_delete);
    // Navigation and typing are consumed while armed.
    for code in [
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::PageDown,
        KeyCode::Char('z'),
        KeyCode::Backspace,
    ] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert!(app.picker.as_ref().unwrap().confirm_delete);
        assert_eq!(selected(&app), 0);
        assert_eq!(app.picker.as_ref().unwrap().query, "");
    }
    // n cancels, keeping the armed target identity untouched.
    app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
    assert!(app.picker.as_ref().unwrap().delete_target.is_none());
    // Esc cancels a re-armed confirmation.
    app.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
    assert!(app.picker.as_ref().unwrap().confirm_delete);
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
    // y confirms for the armed target (the current session stays locked).
    app.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
    assert!(app.notice.as_deref().unwrap().contains("Stop this session"));
}

#[test]
fn palette_command_switches_the_graph_between_classic_and_office() {
    use super::super::App;
    let mut app = App::test_app();
    assert!(!app.office_view, "classic is the default");
    let items = Picker::new(Kind::Commands).items(&app.view);
    assert!(
        items
            .iter()
            .any(|(_, action)| *action == Action::Run(Command::ToggleOfficeView))
    );
    assert!(app.run(Command::ToggleOfficeView));
    assert!(app.office_view);
    assert!(app.notice.as_deref().unwrap_or("").contains("office"));
    assert!(app.run(Command::ToggleOfficeView));
    assert!(!app.office_view);
    assert_eq!(app.notice.as_deref(), Some("Graph style: classic"));
}

use super::super::{App, Theme};
use crate::lean::tui::tests::{drawn_app, painted_at, send_mouse};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

const PRESS: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

/// Where `label` is painted among the picker's item rows.
fn label_at(app: &App, terminal: &Terminal<TestBackend>, label: &str) -> (u16, u16) {
    let rows = app.picker.as_ref().unwrap().drawn.as_ref().unwrap().rows;
    painted_at(terminal, rows, label)
}

fn click_label(app: &mut App, label: &str) {
    let terminal = drawn_app(app, 120, 30);
    let position = label_at(app, &terminal, label);
    send_mouse(app, PRESS, position);
    send_mouse(app, MouseEventKind::Up(MouseButton::Left), position);
}

#[test]
fn mouse_picks_the_painted_item_of_commands_history_and_scrolled_lists() {
    let mut app = App::test_app();
    app.picker = Some(Picker::new(Kind::Commands));
    click_label(&mut app, "Graph style");
    assert!(app.picker.is_none());
    assert!(app.office_view, "toggled exactly once");

    let mut picker = Picker::new(Kind::Commands);
    picker.query = "ceremony".into();
    app.picker = Some(picker);
    click_label(&mut app, "Rigor / ceremony level");
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Rigor);

    for text in ["older entry", "newer entry"] {
        app.view.transcript.push(crate::lean::tui::view::Entry {
            style: Default::default(),
            text: text.into(),
        });
    }
    app.picker = Some(Picker::new(Kind::History));
    click_label(&mut app, "older entry");
    assert!(app.picker.is_none());
    assert_eq!(app.found, Some(app.view.transcript.len() - 2));

    let mut picker = conversation_picker_with(40);
    picker.selected = 30;
    app.picker = Some(picker);
    let terminal = drawn_app(&mut app, 80, 14);
    let drawn = app.picker.as_ref().unwrap().drawn.as_ref().unwrap();
    assert!(drawn.start > 0);
    assert_eq!(drawn.actions.len(), usize::from(drawn.rows.height));
    let label = format!("Session {}", drawn.start + 1);
    let position = label_at(&app, &terminal, &label);
    send_mouse(&mut app, PRESS, position);
    assert!(app.picker.is_none());
    assert_eq!(app.conversation, label.replace("Session ", "session-"));
}

#[test]
fn mouse_picks_themed_agent_and_recipient_rows() {
    use crate::lean::tui::view::TaskRow;

    for ascii in [false, true] {
        let theme = Theme::new(true, ascii);
        let dot = theme.glyphs().dot;
        for (kind, label) in [
            (Kind::Agents, format!("t1 task {dot} Parser {dot} worker")),
            (Kind::Recipients, format!("auditor {dot} end-to-end")),
        ] {
            let mut app = App::test_app();
            app.view.tasks = vec![TaskRow {
                id: "t1".into(),
                title: "Parser".into(),
                status: "working".into(),
                ..Default::default()
            }];
            app.picker = Some(Picker::new(kind));
            let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
            terminal
                .draw(|frame| app.draw_with_theme(frame, &theme))
                .unwrap();
            let position = label_at(&app, &terminal, &label);
            send_mouse(&mut app, PRESS, position);
            assert!(app.picker.is_none());
            if kind == Kind::Agents {
                assert_eq!(app.selected, "worker:t1");
            } else {
                assert_eq!(app.input.text, "@auditor ");
            }
        }
    }
}

#[test]
fn mouse_opens_the_painted_project() {
    use crate::lean::{daemon::Client, daemon::socket, tui::workspace::ProjectConn};
    use serde_json::json;

    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().canonicalize().unwrap().join("second");
    std::fs::create_dir(&project).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket(directory.path())).unwrap();
    let listed = project.to_string_lossy().into_owned();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let _: serde_json::Value = crate::transport::read(&mut reader).unwrap().unwrap();
        let data = json!([{"project": listed, "id": "session-second", "created_ms": 1}]);
        crate::transport::write(reader.get_mut(), &json!({"data": data, "error": null})).unwrap();
    });
    let mut app = App::test_app();
    app.projects = vec![
        ProjectConn::new(directory.path().join("first"), app.client.clone()),
        ProjectConn::new(project.clone(), Client::at(directory.path())),
    ];
    let mut picker = Picker::new(Kind::Projects);
    picker.projects = vec![ProjectItem {
        path: project.to_string_lossy().into_owned(),
        title: "Second project".into(),
    }];
    app.picker = Some(picker);

    click_label(&mut app, "Second project");

    assert!(app.picker.is_none());
    assert_eq!(app.active_project, 1);
    assert_eq!(app.conversation, "session-second");
    server.join().unwrap();
}

/// Presses every cell of the frame outside `items`; none may do anything.
fn assert_inert_outside(app: &mut App, width: u16, height: u16, items: ratatui::layout::Rect) {
    let before = picker_and_background(app);
    for row in 0..height {
        for column in 0..width {
            if !items.contains((column, row).into()) {
                send_mouse(app, PRESS, (column, row));
                send_mouse(app, MouseEventKind::Up(MouseButton::Left), (column, row));
            }
        }
    }
    assert_eq!(picker_and_background(app), before);
}

fn picker_and_background(app: &App) -> String {
    let picker = app.picker.as_ref().expect("picker stays open");
    format!(
        "{} {} {} {} {} {} {:?} {:?} {:?}",
        picker.selected,
        picker.query,
        app.conversation,
        app.input.text,
        app.selected,
        app.scroll,
        app.offset,
        app.navigation,
        app.text_selection.text(),
    )
}

#[test]
fn mouse_ignores_everything_but_a_left_press_on_a_painted_item() {
    use crate::lean::tasks::Team;

    for (width, height) in [(80, 24), (30, 12), (30, 6), (12, 5)] {
        let mut app = App::test_app();
        app.input.insert_str("draft");
        let mut picker = Picker::rigor(&app.view);
        picker.status = Some("Status header".into());
        picker.recommendation = Some((Team::Feature, "Reason header".into()));
        app.picker = Some(picker);
        drawn_app(&mut app, width, height);
        let rows = app.picker.as_ref().unwrap().drawn.as_ref().unwrap().rows;
        assert!(rows.right() <= width && rows.bottom() <= height);
        assert_inert_outside(&mut app, width, height, rows);
        for kind in [
            MouseEventKind::Down(MouseButton::Right),
            MouseEventKind::Down(MouseButton::Middle),
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Moved,
            MouseEventKind::ScrollLeft,
        ] {
            send_mouse(&mut app, kind, (rows.x, rows.y));
            assert!(app.picker.is_some(), "{kind:?}");
        }
    }

    // The empty-state row, and a frame before the first draw.
    let mut app = App::test_app();
    let mut picker = Picker::new(Kind::Commands);
    picker.query = "no such entry".into();
    app.picker = Some(picker);
    drawn_app(&mut app, 80, 24);
    assert!(app.picker.as_ref().unwrap().drawn.is_none());
    assert_inert_outside(&mut app, 80, 24, Default::default());
    app.picker = Some(Picker::new(Kind::Commands));
    assert_inert_outside(&mut app, 80, 24, Default::default());
    send_mouse(&mut app, MouseEventKind::ScrollDown, (40, 12));
    assert_eq!(selected(&app), 0);
}

#[test]
fn mouse_rejects_geometry_that_no_longer_matches_the_picker() {
    use crate::lean::tui::view::{Entry, TaskRow};

    let history = |app: &mut App, text: &str| {
        app.view.transcript.push(Entry {
            style: Default::default(),
            text: text.into(),
        });
    };
    let task = |id: &str| TaskRow {
        id: id.into(),
        title: "Parser".into(),
        status: "working".into(),
        ..Default::default()
    };
    type Change = fn(&mut App);
    let changes: [(Kind, &str, Change); 9] = [
        (Kind::Conversations, "Session 1", |app| {
            drawn_app(app, 10, 4);
        }),
        (Kind::Conversations, "Session 1", |app| {
            app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        }),
        (Kind::Conversations, "Session 1", |app| app.paste("s")),
        (Kind::Conversations, "Session 1", |app| {
            app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }),
        (Kind::Conversations, "Session 1", |app| {
            let picker = app.picker.as_mut().unwrap();
            let items = picker.conversations[..2].to_vec();
            picker.set_conversations(items, &app.view);
        }),
        (Kind::Conversations, "Session 1", |app| {
            let picker = app.picker.as_mut().unwrap();
            picker.conversations.rotate_left(1);
        }),
        (Kind::Conversations, "Session 1", |app| {
            app.picker.as_mut().unwrap().status = Some("Loading sessions...".into());
        }),
        (Kind::History, "older entry", |app| {
            app.view.transcript[0].text = "  ".into();
        }),
        (Kind::Agents, "t1 task", |app| {
            app.view.tasks[0].id = "t2".into();
        }),
    ];
    for (kind, label, change) in changes {
        let mut app = App::test_app();
        history(&mut app, "older entry");
        history(&mut app, "newer entry");
        app.view.tasks = vec![task("t1")];
        app.picker = Some(if kind == Kind::Conversations {
            conversation_picker_with(3)
        } else {
            Picker::new(kind)
        });
        let terminal = drawn_app(&mut app, 120, 30);
        let position = label_at(&app, &terminal, label);
        change(&mut app);
        let conversation = app.conversation.clone();
        send_mouse(&mut app, PRESS, position);
        assert!(app.picker.is_some(), "{kind:?} activated a stale row");
        assert_eq!(app.conversation, conversation);
        assert_eq!(app.found, None);

        // Drawing again makes the rows valid.
        let terminal = drawn_app(&mut app, 120, 30);
        let rows = app.picker.as_ref().unwrap().drawn.as_ref();
        if let Some(rows) = rows.map(|drawn| drawn.rows) {
            assert!(
                terminal
                    .backend()
                    .buffer()
                    .area
                    .contains(rows.as_position())
            );
            send_mouse(&mut app, PRESS, (rows.x, rows.y));
            assert!(app.picker.is_none(), "{kind:?} ignored a fresh row");
        }
    }
}

#[test]
fn mouse_wheel_moves_one_entry_inside_the_picker_only() {
    let mut app = App::test_app();
    app.scroll = 7;
    app.picker = Some(conversation_picker_with(12));
    send_mouse(&mut app, MouseEventKind::ScrollDown, (40, 12));
    assert_eq!(selected(&app), 0, "wheel before the first draw");
    drawn_app(&mut app, 80, 24);
    let area = app.picker.as_ref().unwrap().drawn.as_ref().unwrap().area;
    let inside = (area.x, area.y);
    let before = (app.offset, app.navigation.clone(), app.selected.clone());
    for (kind, expected) in [
        (MouseEventKind::ScrollUp, 11),
        (MouseEventKind::ScrollDown, 0),
        (MouseEventKind::ScrollDown, 1),
    ] {
        send_mouse(&mut app, kind, inside);
        assert_eq!(selected(&app), expected);
    }
    for outside in [(0, 0), (area.right(), area.y), (area.x, area.bottom())] {
        send_mouse(&mut app, MouseEventKind::ScrollDown, outside);
        assert_eq!(selected(&app), 1);
    }
    assert_eq!(app.scroll, 7);
    assert_eq!(
        (app.offset, app.navigation.clone(), app.selected.clone()),
        before
    );

    app.picker.as_mut().unwrap().query = "Session".into();
    app.show_help(Help::Chat);
    drawn_app(&mut app, 80, 8);
    send_mouse(&mut app, MouseEventKind::ScrollDown, inside);
    send_mouse(&mut app, PRESS, inside);
    assert!(app.help_scroll > 0);
    assert_eq!(selected(&app), 1);
    assert_eq!(app.picker.as_ref().unwrap().query, "Session");
    app.help = None;

    for count in [0, 1] {
        for (width, height) in [(80, 24), (12, 5), (8, 3)] {
            app.picker = Some(conversation_picker_with(count));
            drawn_app(&mut app, width, height);
            send_mouse(
                &mut app,
                MouseEventKind::ScrollDown,
                (width / 2, height / 2),
            );
            send_mouse(&mut app, MouseEventKind::ScrollUp, (width / 2, height / 2));
            assert_eq!(selected(&app), 0);
        }
    }
}

#[test]
fn mouse_release_after_a_pick_does_not_reach_the_native_terminal() {
    let mut app = App::test_app();
    app.open_details("worker:t1".into());
    app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    let received = app.bind_native_input_for_test();
    app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    assert!(app.native_focused());
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations.push(ConversationItem {
        id: app.conversation.clone(),
        project: app.project.clone(),
        title: "Current work".into(),
    });
    app.picker = Some(picker);

    // Click where the item row overlaps the terminal it covers.
    let terminal = drawn_app(&mut app, 120, 30);
    let row = label_at(&app, &terminal, "Current work").1;
    let details = app.details.as_ref().unwrap();
    let native = details.native_areas[details.active_panel];
    let position = (native.x + 10, row);
    assert!(native.contains(position.into()));
    let dragged = (position.0 + 1, position.1);
    let forwarded = || {
        received
            .try_iter()
            .filter_map(|command| match command {
                crate::lean::tui::native_view::Command::Input(
                    crate::lean::terminal::Input::Mouse { event },
                ) => Some(event.kind),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let release = MouseEventKind::Up(MouseButton::Left);
    // Some terminals report motion with the button held as another press.
    send_mouse(&mut app, PRESS, position);
    for kind in [drag, PRESS, drag, release] {
        send_mouse(&mut app, kind, dragged);
    }

    assert!(app.picker.is_none());
    assert!(app.native_focused());
    assert_eq!(forwarded(), []);
    // The next click belongs to the terminal again.
    for kind in [PRESS, release] {
        send_mouse(&mut app, kind, position);
    }
    assert_eq!(forwarded(), [PRESS, release]);

    // A release the terminal never reported does not cost the next click.
    app.picker_release_pending = true;
    for kind in [MouseEventKind::Moved, PRESS] {
        send_mouse(&mut app, kind, position);
    }
    assert_eq!(forwarded(), [MouseEventKind::Moved, PRESS]);
}

#[test]
fn delete_asks_before_deleting_and_dismissing_changes_nothing() {
    let press = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
    for dismiss in [KeyCode::Char('n'), KeyCode::Esc] {
        let mut app = App::test_app();
        let mut picker = Picker::new(Kind::Conversations);
        picker.conversations.push(ConversationItem {
            id: "other".into(),
            project: app.project.clone(),
            title: "Other work".into(),
        });
        app.picker = Some(picker);

        press(&mut app, KeyCode::Char('x'));
        let picker = app.picker.as_ref().unwrap();
        assert_eq!(picker.query, "x");
        assert!(!picker.confirm_delete);
        press(&mut app, KeyCode::Backspace);

        press(&mut app, KeyCode::Delete);
        assert!(app.picker.as_ref().unwrap().confirm_delete);
        press(&mut app, dismiss);

        let picker = app.picker.as_ref().unwrap();
        assert!(!picker.confirm_delete);
        assert!(picker.delete_target.is_none());
        assert_eq!(picker.conversations.len(), 1);
        assert!(app.conversation_deletions.is_empty());
        assert!(app.notice.is_none());
    }
}

#[test]
fn unsaved_work_asks_again_before_the_session_is_deleted() {
    let mut app = App::test_app();
    let target = ConversationItem {
        id: "old-session".into(),
        project: app.project.clone(),
        title: "Old session".into(),
    };
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations.push(target.clone());
    picker.delete_target = Some(target.clone());
    app.picker = Some(picker);
    let refusal = format!("{}: draft.txt", crate::lean::daemon::UNSAVED_WORK);
    app.apply_conversation_deleted(
        app.conversation_key(&target.id),
        target.project.clone(),
        Err(refusal),
    );

    let picker = app.picker.as_ref().unwrap();
    assert!(picker.confirm_delete && picker.discard_work);
    assert!(picker.status.as_deref().unwrap().contains("draft.txt"));
    app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    let picker = app.picker.as_ref().unwrap();
    assert!(!picker.confirm_delete && !picker.discard_work);

    let reply = serde_json::json!({"kept_branch": "feat/result"});
    app.apply_conversation_deleted(app.conversation_key(&target.id), target.project, Ok(reply));
    assert!(
        app.notice
            .as_deref()
            .unwrap()
            .contains("Branch feat/result is kept")
    );
    assert!(app.picker.as_ref().unwrap().conversations.is_empty());
}
