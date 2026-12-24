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

    app.key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::NONE));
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

    app.key(KeyEvent::new(KeyCode::Char('D'), KeyModifiers::NONE));
    assert!(
        app.flow_editor.is_some(),
        "D in plan review opens the retire confirmation dialog"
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

#[test]
fn delete_asks_before_deleting_and_dismissing_changes_nothing() {
    use super::super::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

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
