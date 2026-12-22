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
        conversation: app.conversation.clone(),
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

    for alternative in [false, true] {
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
        if alternative {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let request = received
            .recv_timeout(std::time::Duration::from_secs(2))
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

    app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    assert_eq!(
        app.picker.as_ref().map(|picker| picker.kind),
        Some(Kind::Rigor)
    );
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let request = received
        .recv_timeout(std::time::Duration::from_secs(2))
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

    app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
    assert!(
        app.flow_editor.is_some(),
        "d in plan review opens the retire confirmation dialog"
    );
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    let request = received
        .recv_timeout(std::time::Duration::from_secs(2))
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
fn picker_enter_guards_stale_index_and_slash_empty_match_keeps_fallback() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::test_app();
    app.input.insert_str("draft");
    // Stale Enter on a non-slash picker closes without dispatching.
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
    // Empty SlashCommands match falls back to inserting "/<query>".
    app.input.clear();
    let mut slash = Picker::new(Kind::SlashCommands);
    slash.query = "no-such-command-xyz".into();
    slash.selected = 99;
    app.picker = Some(slash);
    assert!(app.picker.as_ref().unwrap().items(&app.view).is_empty());
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.input.text, "/no-such-command-xyz");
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
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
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
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(app.picker.as_ref().unwrap().confirm_delete);
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
    // y confirms for the armed target (the current session stays locked).
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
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
