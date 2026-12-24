use super::*;
use crate::config::ProviderKind;
use crate::lean::tui::config::DiscoveryTarget;
use crossterm::event::KeyEvent;
use serde_json::json;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc;

#[test]
fn reopening_details_restores_independent_workbench_tab_state() {
    use crate::lean::tui::WorkbenchTab;

    let mut app = App::test_app();
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Diff);
    for (tab, (scroll, query)) in [
        (WorkbenchTab::Summary, (3, "summary query")),
        (WorkbenchTab::Conversation, (8, "conversation query")),
        (WorkbenchTab::Diff, (13, "diff query")),
    ] {
        app.workbench_memory
            .insert(("worker:t1".into(), tab), (scroll, query.into()));
    }

    app.restore_details("worker:t1");
    let details = app.details.as_mut().unwrap();
    assert_eq!((details.scroll, details.query.as_str()), (13, "diff query"));
    details.prepare_workbench_details(None, WorkbenchTab::Summary);
    assert_eq!(
        (details.scroll, details.query.as_str()),
        (3, "summary query")
    );
    details.prepare_workbench_details(Some(WorkbenchTab::Summary), WorkbenchTab::Conversation);
    assert_eq!(
        (details.scroll, details.query.as_str()),
        (8, "conversation query")
    );
    details.prepare_workbench_details(Some(WorkbenchTab::Conversation), WorkbenchTab::Diff);
    assert_eq!((details.scroll, details.query.as_str()), (13, "diff query"));
}

#[test]
fn delayed_a_to_b_to_a_reuses_the_active_fetch_and_single_worker() {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let mut requests = 0;
        while let Some(request) = crate::transport::read::<serde_json::Value>(&mut reader).unwrap()
        {
            assert_eq!(request["request"]["op"], "result_document_content");
            assert_eq!(request["request"]["id"], "A");
            if requests == 0 {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            let done = requests == 1;
            let offset = request["request"]["offset"].as_u64().unwrap();
            requests += 1;
            crate::transport::write(
                reader.get_mut(),
                &json!({"data":{"text":"café","next_offset":offset + 1,"done":done},"error":null}),
            )
            .unwrap();
            if done {
                break;
            }
        }
        requests
    });
    let (updates, receiver) = crate::lean::tui::update_channel(8);
    let client = Client::at(state.path());
    let coordinator = ResultFetchCoordinator::new();
    let request = |id: &str, selection| ResultFetchRequest {
        identity: ResultFetchIdentity {
            conversation: "conversation".into(),
            generation: 7,
            key: "orchestrator".into(),
            id: format!("result_document:{id}"),
        },
        selection,
        metadata: json!({"id":id,"path":"output.md","source_commit":"12345678"}),
        client: client.clone(),
        updates: updates.clone(),
    };
    coordinator.select(Some(request("A", 1)));
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    coordinator.select(Some(request("B", 2)));
    coordinator.select(Some(request("A", 3)));
    release_tx.send(()).unwrap();
    let update = receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(
        matches!(update, Update::ResultDocument { id, selection: 3, .. } if id == "result_document:A")
    );
    assert_eq!(server.join().unwrap(), 2);
}

#[test]
fn changing_conversation_cancels_partial_content_before_fetching_the_new_session() {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let request = crate::transport::read::<serde_json::Value>(&mut reader)
            .unwrap()
            .unwrap();
        assert_eq!(request["request"]["conversation"], "session-a");
        started_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        crate::transport::write(
            reader.get_mut(),
            &json!({"data":{"text":"partial A","next_offset":9,"done":false},"error":null}),
        )
        .unwrap();
        drop(reader);

        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream);
        let request = crate::transport::read::<serde_json::Value>(&mut reader)
            .unwrap()
            .unwrap();
        assert_eq!(request["request"]["conversation"], "session-b");
        assert_eq!(request["request"]["id"], "B");
        crate::transport::write(
            reader.get_mut(),
            &json!({"data":{"text":"complete B","next_offset":9,"done":true},"error":null}),
        )
        .unwrap();
        2
    });
    let (updates, receiver) = crate::lean::tui::update_channel(8);
    let client = Client::at(state.path());
    let coordinator = ResultFetchCoordinator::new();
    let request = |conversation: &str, id: &str, selection| ResultFetchRequest {
        identity: ResultFetchIdentity {
            conversation: conversation.into(),
            generation: 7,
            key: "orchestrator".into(),
            id: format!("result_document:{id}"),
        },
        selection,
        metadata: json!({"id":id,"path":"output.md","source_commit":"12345678"}),
        client: client.clone(),
        updates: updates.clone(),
    };
    coordinator.select(Some(request("session-a", "A", 1)));
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    coordinator.select(Some(request("session-b", "B", 1)));
    release_tx.send(()).unwrap();
    let update = receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(
        matches!(update, Update::ResultDocument { conversation, id, .. } if conversation == "session-b" && id == "result_document:B")
    );
    assert_eq!(server.join().unwrap(), 2);
    assert_eq!(
        std::fs::read_dir(state.path().join("inspection-cache"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn session_owner_fetch_coalesces_repeated_keys_and_keeps_only_latest_target() {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut targets = Vec::new();
        for index in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let request = crate::transport::read::<serde_json::Value>(&mut reader)
                .unwrap()
                .unwrap();
            assert_eq!(request["request"]["op"], "sessions");
            targets.push(
                request["request"]["conversation"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            );
            if index == 0 {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            crate::transport::write(reader.get_mut(), &json!({"data":[],"error":null})).unwrap();
        }
        targets
    });
    let (updates, receiver) = crate::lean::tui::update_channel(8);
    let mut app = App::test_app();
    app.client = Client::at(state.path());
    app.updates = updates;
    app.conversation = "A".into();
    app.fetch_workbench_sessions();
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    for _ in 0..1000 {
        app.fetch_workbench_sessions();
    }
    assert_eq!(app.workbench_sessions_request_id, 1);
    app.conversation = "B".into();
    app.generation += 1;
    app.fetch_workbench_sessions();
    app.conversation = "C".into();
    app.generation += 1;
    app.fetch_workbench_sessions();
    assert_eq!(app.workbench_sessions_request_id, 1);
    release_tx.send(()).unwrap();
    app.apply_update(
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
    );
    assert_eq!(app.workbench_sessions_request_id, 2);
    app.apply_update(
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
    );
    assert!(app.workbench_sessions_inflight.is_none());
    assert_eq!(server.join().unwrap(), ["A", "C"]);
}

#[test]
fn conversation_picker_and_delete_return_before_daemon_reply_and_keep_new_context() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        for operation in ["conversations", "delete_session"] {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let request = crate::transport::read::<serde_json::Value>(&mut reader)
                .unwrap()
                .unwrap();
            assert_eq!(request["request"]["op"], operation);
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            let data = if operation == "conversations" {
                json!([{"id":"other","goal":"Other session"}])
            } else {
                json!({})
            };
            crate::transport::write(reader.get_mut(), &json!({"data":data,"error":null})).unwrap();
        }
    });
    let (updates, receiver) = crate::lean::tui::update_channel(8);
    let mut app = App::test_app();
    app.client = Client::at(state.path());
    app.updates = updates;
    app.input = InputBuffer::with_text("unsent 👩‍💻");
    // These handlers must return while the server is held, without a timing threshold.
    app.open_conversation_picker();
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(
        app.picker
            .as_ref()
            .unwrap()
            .status
            .as_ref()
            .unwrap()
            .contains("Loading")
    );
    app.picker.as_mut().unwrap().query = "Other".into();
    release_tx.send(()).unwrap();
    app.apply_update(
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
    );
    assert_eq!(app.picker.as_ref().unwrap().query, "Other");
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    started_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let current = app.conversation.clone();
    app.open("other".into());
    assert_eq!(
        app.conversation, current,
        "cannot enter a session being deleted"
    );
    app.projects = vec![
        workspace::ProjectConn {
            path: state.path().join("project-a"),
            name: "A".into(),
            client: app.client.clone(),
            branch: None,
            conversations: Vec::new(),
        },
        workspace::ProjectConn {
            path: state.path().join("project-b"),
            name: "B".into(),
            client: Client::at(&state.path().join("other-state")),
            branch: None,
            conversations: Vec::new(),
        },
    ];
    app.switch_project(1, Some("other".into()));
    assert_eq!(app.active_project, 0);
    assert_eq!(app.client.state_dir(), state.path());
    assert_eq!(app.conversation, current);
    app.projects.clear();

    app.picker = Some(Picker::new(Kind::Commands));
    app.picker.as_mut().unwrap().query = "new query".into();
    app.picker.as_mut().unwrap().selected = 3;
    release_tx.send(()).unwrap();
    app.apply_update(
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
    );
    assert_eq!(app.picker.as_ref().unwrap().query, "new query");
    assert_eq!(app.picker.as_ref().unwrap().selected, 3);
    assert_eq!(app.input.text, "unsent 👩‍💻");
    assert!(app.conversation_deletions.is_empty());
    app.picker = Some(Picker::new(Kind::Conversations));
    app.apply_conversations(
        app.client.state_dir().to_string_lossy().into_owned(),
        app.conversations_request_id,
        Ok(json!([{"id":"other", "goal":"Stale deleted session"}])),
    );
    assert!(
        !app.picker
            .as_ref()
            .unwrap()
            .conversations
            .iter()
            .any(|item| item.id == "other")
    );
    server.join().unwrap();
}

#[test]
fn deletion_replies_keep_other_pending_decisions_and_their_selection() {
    let mut app = App::test_app();
    let first = palette::ConversationItem {
        id: "first".into(),
        project: "p".into(),
        title: "First".into(),
    };
    let second = palette::ConversationItem {
        id: "second".into(),
        project: "p".into(),
        title: "Second".into(),
    };
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations = vec![first.clone(), second.clone()];
    picker.selected = 1;
    picker.status = Some("Deleting session...".into());
    picker.delete_target = Some(second.clone());
    app.picker = Some(picker);
    app.conversation_deletions
        .insert((first.project.clone(), first.id.clone()));
    app.conversation_deletions
        .insert((second.project.clone(), second.id.clone()));
    app.apply_conversation_deleted(
        first.project.clone(),
        first.id.clone(),
        Err("RAW first deletion failure".into()),
    );
    assert!(app.notice.as_ref().unwrap().contains("first"));
    assert!(
        app.notice
            .as_ref()
            .unwrap()
            .contains("RAW first deletion failure")
    );
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(picker.delete_target, Some(second.clone()));
    assert_eq!(picker.status.as_deref(), Some("Deleting session..."));
    assert_eq!(picker.selected, 1);
    app.apply_conversation_deleted(second.project.clone(), second.id.clone(), Ok(json!({})));
    assert!(app.notice.as_ref().unwrap().contains("second"));
    let picker = app.picker.as_ref().unwrap();
    assert!(picker.delete_target.is_none());
    assert_eq!(picker.conversations, vec![first]);
    assert!(app.conversation_deletions.is_empty());
}

#[test]
fn saved_panels_keep_only_their_own_tab_memory() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = App::test_app();
    for index in 0..40 {
        let key = format!("worker:t{index}");
        app.open_details(key.clone());
        let details = app.details.as_mut().unwrap();
        details.query = format!("query {index}");
        details.scroll = index;
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.details.is_none());
        let saved = &app.detail_states[&(app.conversation.clone(), key.clone())];
        assert!(
            saved
                .workbench_memory
                .keys()
                .all(|(target, _)| target == &key)
        );
        assert!(saved.scroll_memory.keys().all(|(target, _)| target == &key));
        assert!(saved.query_memory.keys().all(|(target, _)| target == &key));
    }
    assert_eq!(
        app.detail_states
            .values()
            .map(|panel| panel.workbench_memory.len())
            .sum::<usize>(),
        40
    );
    for index in (0..40).rev() {
        app.open_details(format!("worker:t{index}"));
        let details = app.details.as_ref().unwrap();
        assert_eq!(details.query, format!("query {index}"));
        assert_eq!(details.scroll, index);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    }
}

#[test]
fn round_shortcuts_fetch_each_selected_snapshot_and_scrolling_does_not_refetch_it() {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let uuid = "550e8400-e29b-41d4-a716-446655440000";
    let server = std::thread::spawn(move || {
        for round in [1, 2] {
            for op in ["task_rounds", "task_round", "result_documents"] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(stream);
                let request = crate::transport::read::<Value>(&mut reader)
                    .unwrap()
                    .unwrap();
                assert_eq!(request["request"]["op"], op);
                let data = match op {
                    "task_rounds" => json!([{"round":1},{"round":2}]),
                    "task_round" => {
                        assert_eq!(request["request"]["round"], round);
                        json!({"id":uuid,"round":round,"status":"done","report":format!("Retained report for round {round}"),"turns":[]})
                    }
                    _ => json!([]),
                };
                crate::transport::write(reader.get_mut(), &json!({"data":data,"error":null}))
                    .unwrap();
            }
        }
    });
    let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
    app.view.plan = Some("plan".into());
    app.view.tasks.push(view::TaskRow {
        id: "t1".into(),
        uuid: Some(uuid.into()),
        round: 2,
        ..Default::default()
    });
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
    let mut details = Details::new("worker:t1".into());
    details.task_uuid = Some(uuid.into());
    details.available_rounds = vec![1, 2];
    details.prepare_workbench_details(None, WorkbenchTab::Conversation);
    app.details = Some(details);
    for (key, round) in [(',', 1), ('.', 2)] {
        app.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        let update = updates
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(matches!(&update, Update::Task { round: actual, .. } if *actual == round));
        app.apply_update(update);
        let details = app.details.as_ref().unwrap();
        assert_eq!(details.task.as_ref().unwrap()["round"], round);
        let document = details
            .documents
            .get("result")
            .expect("round report loaded");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let page = loop {
            if let Some(page) = document.viewport(80, 30, 0, false).unwrap() {
                break page;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert!(
            page.lines
                .iter()
                .any(|(_, text)| text.contains(&format!("Retained report for round {round}")))
        );
        let request = app.task_request_id;
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(
            app.task_request_id, request,
            "scrolling reuses the selected snapshot"
        );
    }
    server.join().unwrap();
}

#[test]
fn apply_model_candidates_drops_stale_generation() {
    use crate::lean::tui::config::ConfigEditor;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
    app.config_editor = Some(
        ConfigEditor::new(
            include_str!("../../../../../examples/antislop.toml"),
            "antislop.toml".into(),
        )
        .unwrap(),
    );
    let model = app
        .config_editor
        .as_ref()
        .unwrap()
        .fields
        .iter()
        .position(|field| {
            field.path
                == [
                    "profiles".to_owned(),
                    "agent".to_owned(),
                    "model".to_owned(),
                ]
        })
        .unwrap();
    {
        let editor = app.config_editor.as_mut().unwrap();
        editor.selected = model;
        editor.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    }
    // Opening the picker established the current discovery generation.
    let generation = app
        .config_editor
        .as_ref()
        .unwrap()
        .discovery
        .as_ref()
        .unwrap()
        .generation;
    let profile_path = vec!["profiles".to_owned(), "agent".to_owned()];
    let reply =
        |generation: u64, provider: ProviderKind, models: Vec<&str>| Update::ModelCandidates {
            project: dir.path().to_string_lossy().into_owned(),
            editor_path: "antislop.toml".into(),
            profile_path: profile_path.clone(),
            target: agy_target(provider, vec![]),
            generation,
            result: crate::config::ModelListing {
                models: models.into_iter().map(str::to_owned).collect(),
                source: crate::config::ListingSource::Live,
                failure: None,
            },
        };
    // An out-of-order reply from an older or later generation changes nothing.
    app.apply_update(reply(generation + 1, ProviderKind::Agy, vec!["stale"]));
    let editor = app.config_editor.as_ref().unwrap();
    assert!(editor.discovery.as_ref().unwrap().candidates.is_empty());
    assert_eq!(editor.fields[model].input.text, "");
    // The current generation with a switched provider is dropped as well.
    app.apply_update(reply(generation, ProviderKind::Claude, vec!["stale"]));
    let editor = app.config_editor.as_ref().unwrap();
    assert!(editor.discovery.as_ref().unwrap().candidates.is_empty());
    // The live generation and provider land in the picker's candidate list.
    app.apply_update(reply(generation, ProviderKind::Agy, vec!["fresh-model"]));
    let editor = app.config_editor.as_ref().unwrap();
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["fresh-model"]
    );
    assert!(editor.model_picker.is_some());
    assert_eq!(
        editor.fields[model].input.text, "",
        "a reply never writes into the field"
    );
}

fn agy_target(provider: ProviderKind, args: Vec<String>) -> DiscoveryTarget {
    DiscoveryTarget {
        provider,
        binary: PathBuf::from("agy"),
        args,
        workspace: PathBuf::new(),
    }
}

#[test]
fn apply_model_candidates_routes_to_background_project_draft() {
    use crate::lean::tui::config::ConfigEditor;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
    // The editor that started the fetch was for a project since switched
    // away from; it now lives in `config_drafts` under its project key.
    let mut background = ConfigEditor::new(
        include_str!("../../../../../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap();
    let model = background
        .fields
        .iter()
        .position(|field| {
            field.path
                == [
                    "profiles".to_owned(),
                    "agent".to_owned(),
                    "model".to_owned(),
                ]
        })
        .unwrap();
    background.selected = model;
    background.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let generation = background.discovery.as_ref().unwrap().generation;
    let background_key = "background-project".to_owned();
    app.config_drafts.insert(background_key.clone(), background);
    // A different editor is active for the current project.
    app.config_editor = Some(
        ConfigEditor::new(
            include_str!("../../../../../examples/antislop.toml"),
            "antislop.toml".into(),
        )
        .unwrap(),
    );
    let reply = |generation: u64, args: Vec<String>, models: Vec<&str>| Update::ModelCandidates {
        project: background_key.clone(),
        editor_path: "antislop.toml".into(),
        profile_path: vec!["profiles".to_owned(), "agent".to_owned()],
        target: agy_target(ProviderKind::Agy, args),
        generation,
        result: crate::config::ModelListing {
            models: models.into_iter().map(str::to_owned).collect(),
            source: crate::config::ListingSource::Live,
            failure: None,
        },
    };
    // Args drift: the reply belongs to a different command and is dropped.
    app.apply_update(reply(generation, vec!["--other".into()], vec!["stale"]));
    assert!(
        app.config_drafts[&background_key]
            .discovery
            .as_ref()
            .unwrap()
            .candidates
            .is_empty()
    );
    // The matching reply lands in the background draft, not the active one.
    app.apply_update(reply(generation, vec![], vec!["background-model"]));
    assert_eq!(
        app.config_drafts[&background_key]
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["background-model"]
    );
    assert_eq!(
        app.config_editor.as_ref().unwrap().fields[model].input.text,
        ""
    );
    assert!(app.config_editor.as_ref().unwrap().discovery.is_none());
}

fn config_editor_for_test() -> crate::lean::tui::config::ConfigEditor {
    crate::lean::tui::config::ConfigEditor::new(
        include_str!("../../../../../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap()
}

#[test]
fn inactive_config_failures_stay_on_the_owning_draft() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
    let mut background = config_editor_for_test();
    let index = background
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    background.fields[index].input = InputBuffer::with_text("false");
    let background_inputs = background.inputs();
    let background_key = "background-project".to_owned();
    app.config_drafts.insert(background_key.clone(), background);
    app.config_editor = Some(config_editor_for_test());
    app.notice = Some("active notice".into());

    // Load failure for the inactive project: raw reason on its own draft,
    // active notice and active draft untouched.
    app.apply_update(Update::Config {
        project: background_key.clone(),
        save: false,
        reply: Err("background load exploded".into()),
    });
    let background = &app.config_drafts[&background_key];
    assert_eq!(background.status, "background load exploded");
    assert_eq!(background.inputs(), background_inputs, "draft preserved");
    assert_eq!(app.notice.as_deref(), Some("active notice"));
    assert_eq!(app.config_editor.as_ref().unwrap().status, "");

    // Save failure for the inactive project likewise stays on its draft.
    app.apply_update(Update::Config {
        project: background_key.clone(),
        save: true,
        reply: Err("background save exploded".into()),
    });
    assert_eq!(
        app.config_drafts[&background_key].status,
        "background save exploded"
    );
    assert_eq!(app.notice.as_deref(), Some("active notice"));

    // An active failure still surfaces globally, bare.
    let active = app.client.state_dir().to_string_lossy().into_owned();
    app.apply_update(Update::Config {
        project: active,
        save: false,
        reply: Err("active load exploded".into()),
    });
    assert_eq!(app.notice.as_deref(), Some("active load exploded"));
    assert_eq!(
        app.config_editor.as_ref().unwrap().status,
        "active load exploded"
    );
}

#[test]
fn inactive_config_failure_without_a_draft_is_labelled_with_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
    app.config_editor = Some(config_editor_for_test());
    app.apply_update(Update::Config {
        project: "background-project".into(),
        save: false,
        reply: Err("orphan load exploded".into()),
    });
    assert_eq!(
        app.notice.as_deref(),
        Some("background-project: orphan load exploded")
    );
    assert_eq!(app.config_editor.as_ref().unwrap().status, "");
}

fn discovery_editor_for_test(source: &str, path: &str) -> crate::lean::tui::config::ConfigEditor {
    let mut editor = crate::lean::tui::config::ConfigEditor::new(source, path.into()).unwrap();
    let model = editor
        .fields
        .iter()
        .position(|field| {
            field.path
                == [
                    "profiles".to_owned(),
                    "agent".to_owned(),
                    "model".to_owned(),
                ]
        })
        .unwrap();
    editor.fields[model].input = crate::lean::tui::InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor
}

fn write_relative_wrapper(project: &std::path::Path, model: &str) {
    use std::os::unix::fs::PermissionsExt;
    let wrapper = project.join("wrapper");
    std::fs::write(&wrapper, format!("#!/bin/sh\nprintf '{model}\\n'")).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn discovery_switching_projects_uses_each_owner_directory_with_real_spawns() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let project_a = tempfile::tempdir().unwrap();
    let project_b = tempfile::tempdir().unwrap();
    let state_a = tempfile::tempdir().unwrap();
    let state_b = tempfile::tempdir().unwrap();
    write_relative_wrapper(project_a.path(), "a-model");
    write_relative_wrapper(project_b.path(), "b-model");
    let a = project_a.path().canonicalize().unwrap();
    let b = project_b.path().canonicalize().unwrap();
    // One shared global config for both projects: its directory must not
    // decide where the relative `wrapper` runs.
    let source = include_str!("../../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"");
    let (mut app, receiver) = App::test_app_with_client(Client::at(state_a.path()));
    app.projects = vec![
        workspace::ProjectConn::new(a.clone(), Client::at(state_a.path())),
        workspace::ProjectConn::new(b.clone(), Client::at(state_b.path())),
    ];
    app.active_project = 0;
    app.config_editor = Some(discovery_editor_for_test(&source, "/global/antislop.toml"));
    // Frontend launched in A: Ctrl+O spawns in A.
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let update_a = recv_candidates(&receiver);
    if let Update::ModelCandidates {
        project, target, ..
    } = &update_a
    {
        assert_eq!(project, &state_a.path().to_string_lossy().into_owned());
        assert_eq!(target.workspace, a);
    } else {
        panic!("expected ModelCandidates for A");
    }
    // Switch to B (leaving A's fetch in flight) with B's draft ready.
    let state_b_key = state_b.path().to_string_lossy().into_owned();
    app.config_drafts.insert(
        state_b_key.clone(),
        discovery_editor_for_test(&source, "/global/antislop.toml"),
    );
    app.switch_project(1, Some("b-conv".into()));
    assert_eq!(app.active_project, 1);
    // B's Ctrl+O must spawn B's wrapper, not A's, despite the frontend's
    // original launch directory.
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let update_b = recv_candidates(&receiver);
    if let Update::ModelCandidates {
        project, target, ..
    } = &update_b
    {
        assert_eq!(project, &state_b_key);
        assert_eq!(target.workspace, b);
    } else {
        panic!("expected ModelCandidates for B");
    }
    app.apply_update(update_b);
    let editor = app.config_editor.as_ref().unwrap();
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["b-model"],
        "project B must return B wrapper's model"
    );
    assert_eq!(
        editor
            .fields
            .iter()
            .find(|field| field.path.last().map(String::as_str) == Some("model"))
            .unwrap()
            .input
            .text,
        "typed-model"
    );
    // The in-flight A reply reaches only A's background draft.
    let state_a_key = state_a.path().to_string_lossy().into_owned();
    app.apply_update(update_a);
    assert_eq!(
        app.config_drafts[&state_a_key]
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["a-model"]
    );
    assert_eq!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["b-model"],
        "A's reply must not overwrite B"
    );
    assert_eq!(
        app.config_drafts[&state_a_key]
            .fields
            .iter()
            .find(|field| field.path.last().map(String::as_str) == Some("model"))
            .unwrap()
            .input
            .text,
        "typed-model"
    );
}

#[test]
fn discovery_shutdown_retires_slow_child_and_descendant_before_timeout() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::time::{Duration, Instant};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let pid_file = project.path().join("child.pid");
    let desc_file = project.path().join("desc.pid");
    const SLEEP: &str = "30.123";
    let wrapper = project.path().join("wrapper");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\necho \"$$\" > {}\nsleep {SLEEP} &\necho \"$!\" > {}\nsleep {SLEEP}\n",
            pid_file.display(),
            desc_file.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let source = include_str!("../../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"");
    let (mut app, _receiver) = App::test_app_with_client(Client::at(state.path()));
    app.projects = vec![workspace::ProjectConn::new(
        project.path().canonicalize().unwrap(),
        Client::at(state.path()),
    )];
    app.active_project = 0;
    app.config_editor = Some(discovery_editor_for_test(&source, "/global/antislop.toml"));
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    assert_eq!(app.discovery_runs.len(), 1, "fetch must be frontend-owned");
    // Wait for both the child and its descendant to report their pids.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !(pid_file.exists() && desc_file.exists()) {
        assert!(Instant::now() < deadline, "discovery child did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let child_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let desc_pid: i32 = std::fs::read_to_string(&desc_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    assert!(
        alive(child_pid) && alive(desc_pid),
        "child/descendant not running"
    );
    let start = Instant::now();
    app.shutdown_discovery();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "shutdown waited for the listing timeout: {:?}",
        start.elapsed()
    );
    assert!(app.discovery_runs.is_empty());
    let deadline = Instant::now() + Duration::from_secs(5);
    while (alive(child_pid) || alive(desc_pid)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(child_pid), "discovery child survived shutdown");
    assert!(!alive(desc_pid), "discovery descendant survived shutdown");
    assert!(!crate::lean::process_tree::listing_contains(&format!(
        "sleep {SLEEP}"
    )));
}

fn write_release_gated_wrapper(project: &std::path::Path, model: &str) {
    use std::os::unix::fs::PermissionsExt;
    let counter = project.join("counter.log");
    let child = project.join("child.pid");
    let desc = project.join("desc.pid");
    let release = project.join("release");
    let wrapper = project.join("wrapper");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf 'invoked\\n' >> {}\necho \"$$\" > {}\nsleep 30.777 &\necho \"$!\" > {}\nwhile [ ! -f {} ]; do sleep 0.05; done\nprintf '{model}\\n'\n",
            counter.display(),
            child.display(),
            desc.display(),
            release.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_args_gated_wrapper(project: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let counter = project.join("counter.log");
    let child = project.join("child.pid");
    let desc = project.join("desc.pid");
    let release = project.join("release");
    let wrapper = project.join("wrapper");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf 'invoked\\n' >> {}\necho \"$$\" > {}\nsleep 30.777 &\necho \"$!\" > {}\nwhile [ ! -f {} ]; do sleep 0.05; done\nif [ \"$1\" = \"--changed\" ]; then printf 'changed-model\\n'; else printf 'original-model\\n'; fi\n",
            counter.display(),
            child.display(),
            desc.display(),
            release.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The next discovery reply. Pollers started by a project switch share the
/// channel, so the first queued update need not be the listing.
fn recv_candidates(receiver: &crate::lean::tui::update_queue::UpdateReceiver) -> Update {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let update = receiver.recv_timeout(left).expect("discovery reply");
        if matches!(update, Update::ModelCandidates { .. }) {
            return update;
        }
    }
}

fn wait_for_pid_file(path: &std::path::Path, label: &str) -> i32 {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse::<i32>()
            && pid > 0
        {
            return pid;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{label} pid file never appeared with a positive pid"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_until_dead(pid: i32, label: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while unsafe { libc::kill(pid, 0) } == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(unsafe { libc::kill(pid, 0) } != 0, "{label} survived");
}

fn counter_count(project: &std::path::Path) -> usize {
    std::fs::read_to_string(project.join("counter.log"))
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn wait_for_counter(project: &std::path::Path, expected: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while counter_count(project) < expected {
        assert!(
            std::time::Instant::now() < deadline,
            "wrapper invocation {expected} never happened"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn set_args_via_app(app: &mut App, text: &str) {
    let editor = app.config_editor.as_mut().unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| {
            field.path == ["profiles".to_owned(), "agent".to_owned(), "args".to_owned()]
        })
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text(text);
    editor.selected = index;
}

fn select_model_via_app(app: &mut App) {
    let editor = app.config_editor.as_mut().unwrap();
    editor.selected = editor
        .fields
        .iter()
        .position(|field| {
            field.path
                == [
                    "profiles".to_owned(),
                    "agent".to_owned(),
                    "model".to_owned(),
                ]
        })
        .unwrap();
}

fn assert_typed_model(app: &App) {
    let editor = app.config_editor.as_ref().unwrap();
    let model = editor
        .fields
        .iter()
        .find(|field| field.path.last().map(String::as_str) == Some("model"))
        .unwrap();
    assert_eq!(model.input.text, "typed-model");
}

fn discovery_app_for(
    project: &std::path::Path,
    state: &std::path::Path,
) -> (App, crate::lean::tui::UpdateReceiver) {
    let source = include_str!("../../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"");
    let (mut app, receiver) = App::test_app_with_client(Client::at(state));
    app.projects = vec![workspace::ProjectConn::new(
        project.canonicalize().unwrap(),
        Client::at(state),
    )];
    app.active_project = 0;
    app.config_editor = Some(discovery_editor_for_test(&source, "/global/antislop.toml"));
    (app, receiver)
}

#[test]
fn discovery_repeated_open_coalesces_one_slow_launch() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write_release_gated_wrapper(project.path(), "slow-model");
    let (mut app, receiver) = discovery_app_for(project.path(), state.path());
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let child = wait_for_pid_file(&project.path().join("child.pid"), "child");
    let desc = wait_for_pid_file(&project.path().join("desc.pid"), "descendant");
    let generation = app
        .config_editor
        .as_ref()
        .unwrap()
        .discovery
        .as_ref()
        .unwrap()
        .generation;
    assert_eq!(app.discovery_runs.len(), 1);
    assert_eq!(counter_count(project.path()), 1);
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    assert_eq!(
        app.discovery_runs.len(),
        1,
        "reopen must not launch a second listing"
    );
    assert_eq!(counter_count(project.path()), 1);
    assert_eq!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .generation,
        generation
    );
    assert!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .inflight
    );
    std::fs::write(project.path().join("release"), "").unwrap();
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    let editor = app.config_editor.as_ref().unwrap();
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["slow-model"]
    );
    assert_eq!(
        editor
            .fields
            .iter()
            .find(|f| f.path.last().map(String::as_str) == Some("model"))
            .unwrap()
            .input
            .text,
        "typed-model"
    );
    app.shutdown_discovery();
    wait_until_dead(child, "child");
    wait_until_dead(desc, "descendant");
}

#[test]
fn discovery_args_drift_retires_without_navigation_launch_and_ctrl_o_replaces() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write_args_gated_wrapper(project.path());
    let (mut app, receiver) = discovery_app_for(project.path(), state.path());
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let first_child = wait_for_pid_file(&project.path().join("child.pid"), "first child");
    let first_desc = wait_for_pid_file(&project.path().join("desc.pid"), "first descendant");
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_args_via_app(&mut app, r#"["--changed"]"#);
    app.config_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        app.discovery_runs.is_empty(),
        "args drift must retire the slow run without launching its replacement"
    );
    wait_until_dead(first_child, "superseded child");
    wait_until_dead(first_desc, "superseded descendant");
    assert_eq!(counter_count(project.path()), 1);

    // The wrapper counts before it records its pid: wait for the new one.
    select_model_via_app(&mut app);
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    wait_for_counter(project.path(), 2);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let second_child = loop {
        let pid = std::fs::read_to_string(project.path().join("child.pid"))
            .unwrap()
            .trim()
            .parse::<i32>();
        match pid {
            Ok(pid) if pid != first_child => break pid,
            _ => {}
        }
        assert!(
            std::time::Instant::now() < deadline,
            "second child pid never appeared"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        app.discovery_runs.len(),
        1,
        "explicit replacement must not duplicate the live run"
    );
    assert!(
        unsafe { libc::kill(second_child, 0) } == 0,
        "replacement child must stay live"
    );
    std::fs::write(project.path().join("release"), "").unwrap();
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    let editor = app.config_editor.as_ref().unwrap();
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["changed-model"]
    );
    assert_eq!(
        editor
            .fields
            .iter()
            .find(|f| f.path.last().map(String::as_str) == Some("model"))
            .unwrap()
            .input
            .text,
        "typed-model"
    );
    app.shutdown_discovery();
    wait_until_dead(second_child, "replacement child");
}

#[test]
fn discovery_invalid_edit_retires_slow_run_and_valid_return_refetches() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write_release_gated_wrapper(project.path(), "slow-model");
    let (mut app, receiver) = discovery_app_for(project.path(), state.path());
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let first_child = wait_for_pid_file(&project.path().join("child.pid"), "first child");
    let first_desc = wait_for_pid_file(&project.path().join("desc.pid"), "first descendant");
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_args_via_app(&mut app, r#"[""]"#);
    app.config_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        app.discovery_runs.is_empty(),
        "invalid target must retire the live run"
    );
    wait_until_dead(first_child, "invalidated child");
    wait_until_dead(first_desc, "invalidated descendant");
    set_args_via_app(&mut app, "[]");
    app.config_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(
        counter_count(project.path()),
        1,
        "returning to the old target must not launch on navigation"
    );
    assert!(app.discovery_runs.is_empty());
    select_model_via_app(&mut app);
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    wait_for_counter(project.path(), 2);
    assert_eq!(app.discovery_runs.len(), 1);
    std::fs::write(project.path().join("release"), "").unwrap();
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    assert_eq!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["slow-model"]
    );
    assert_typed_model(&app);
    app.shutdown_discovery();
}

#[test]
fn discovery_project_switch_preserves_slow_run_for_other_owner() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let project_a = tempfile::tempdir().unwrap();
    let project_b = tempfile::tempdir().unwrap();
    let state_a = tempfile::tempdir().unwrap();
    let state_b = tempfile::tempdir().unwrap();
    write_release_gated_wrapper(project_a.path(), "a-model");
    write_release_gated_wrapper(project_b.path(), "b-model");
    let source = include_str!("../../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"");
    let (mut app, receiver) = App::test_app_with_client(Client::at(state_a.path()));
    app.projects = vec![
        workspace::ProjectConn::new(
            project_a.path().canonicalize().unwrap(),
            Client::at(state_a.path()),
        ),
        workspace::ProjectConn::new(
            project_b.path().canonicalize().unwrap(),
            Client::at(state_b.path()),
        ),
    ];
    app.active_project = 0;
    app.config_editor = Some(discovery_editor_for_test(&source, "/global/antislop.toml"));
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let a_child = wait_for_pid_file(&project_a.path().join("child.pid"), "A child");
    let state_b_key = state_b.path().to_string_lossy().into_owned();
    app.config_drafts.insert(
        state_b_key,
        discovery_editor_for_test(&source, "/global/antislop.toml"),
    );
    app.switch_project(1, Some("b-conv".into()));
    assert_eq!(app.active_project, 1);
    assert_eq!(
        app.discovery_runs.len(),
        1,
        "A's run must survive the switch"
    );
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let b_child = wait_for_pid_file(&project_b.path().join("child.pid"), "B child");
    assert_eq!(app.discovery_runs.len(), 2);
    assert_eq!(counter_count(project_a.path()), 1);
    assert_eq!(counter_count(project_b.path()), 1);
    assert!(unsafe { libc::kill(a_child, 0) } == 0);
    assert!(unsafe { libc::kill(b_child, 0) } == 0);
    std::fs::write(project_a.path().join("release"), "").unwrap();
    std::fs::write(project_b.path().join("release"), "").unwrap();
    for _ in 0..2 {
        let update = recv_candidates(&receiver);
        app.apply_update(update);
    }
    let state_a_key = state_a.path().to_string_lossy().into_owned();
    assert_eq!(
        app.config_drafts[&state_a_key]
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["a-model"]
    );
    assert_eq!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["b-model"]
    );
    app.shutdown_discovery();
    wait_until_dead(a_child, "A child");
    wait_until_dead(b_child, "B child");
}

#[test]
fn discovery_cache_hit_does_not_relaunch_at_app_level() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::os::unix::fs::PermissionsExt;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let counter = project.path().join("counter.log");
    let wrapper = project.path().join("wrapper");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf 'invoked\\n' >> {}\nprintf 'fast-model\\n'\n",
            counter.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (mut app, receiver) = discovery_app_for(project.path(), state.path());
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    assert_eq!(counter_count(project.path()), 1);
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    assert_eq!(
        counter_count(project.path()),
        1,
        "cache hit must not launch"
    );
    assert!(
        !app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .inflight
    );
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_args_via_app(&mut app, r#"["--other"]"#);
    app.config_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(
        counter_count(project.path()),
        1,
        "navigation must not launch changed args"
    );
    assert!(app.discovery_runs.is_empty());
    select_model_via_app(&mut app);
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    assert_eq!(
        counter_count(project.path()),
        2,
        "explicit Ctrl+O must miss the cache for changed args"
    );
    app.shutdown_discovery();
}

#[test]
fn discovery_binary_drift_retires_slow_child_at_app_level() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::os::unix::fs::PermissionsExt;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write_release_gated_wrapper(project.path(), "a-model");
    let fast = project.path().join("fast-wrapper");
    std::fs::write(&fast, "#!/bin/sh\nprintf 'b-model\\n'\n").unwrap();
    std::fs::set_permissions(&fast, std::fs::Permissions::from_mode(0o755)).unwrap();
    let source = include_str!("../../../../../examples/antislop.toml").replace(
        "binary = \"agy\"",
        &format!("binary = \"{}\"", project.path().join("wrapper").display()),
    );
    let (mut app, receiver) = App::test_app_with_client(Client::at(state.path()));
    app.projects = vec![workspace::ProjectConn::new(
        project.path().canonicalize().unwrap(),
        Client::at(state.path()),
    )];
    app.active_project = 0;
    app.config_editor = Some(discovery_editor_for_test(&source, "/global/antislop.toml"));
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let first_child = wait_for_pid_file(&project.path().join("child.pid"), "first child");
    let first_desc = wait_for_pid_file(&project.path().join("desc.pid"), "first descendant");
    app.config_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    {
        let editor = app.config_editor.as_mut().unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| {
                field.path
                    == [
                        "profiles".to_owned(),
                        "agent".to_owned(),
                        "binary".to_owned(),
                    ]
            })
            .unwrap();
        editor.fields[index].input = InputBuffer::with_text(fast.display().to_string());
        editor.selected = index;
    }
    app.config_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        app.discovery_runs.is_empty(),
        "binary drift must retire the slow run without launching its replacement"
    );
    wait_until_dead(first_child, "superseded binary child");
    wait_until_dead(first_desc, "superseded binary descendant");
    assert_eq!(counter_count(project.path()), 1);
    select_model_via_app(&mut app);
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let update = recv_candidates(&receiver);
    app.apply_update(update);
    assert_eq!(
        app.config_editor
            .as_ref()
            .unwrap()
            .discovery
            .as_ref()
            .unwrap()
            .candidates,
        ["b-model"]
    );
    assert_typed_model(&app);
    app.shutdown_discovery();
}

#[test]
fn discovery_reload_retires_slow_run_and_clears_cache() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write_release_gated_wrapper(project.path(), "slow-model");
    let source = include_str!("../../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"");
    let (mut app, _receiver) = App::test_app_with_client(Client::at(state.path()));
    app.projects = vec![workspace::ProjectConn::new(
        project.path().canonicalize().unwrap(),
        Client::at(state.path()),
    )];
    app.active_project = 0;
    let mut editor =
        crate::lean::tui::config::ConfigEditor::new(&source, "/global/antislop.toml".into())
            .unwrap();
    let model = editor
        .fields
        .iter()
        .position(|field| {
            field.path
                == [
                    "profiles".to_owned(),
                    "agent".to_owned(),
                    "model".to_owned(),
                ]
        })
        .unwrap();
    editor.selected = model;
    app.config_editor = Some(editor);
    app.config_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    let child = wait_for_pid_file(&project.path().join("child.pid"), "child");
    let desc = wait_for_pid_file(&project.path().join("desc.pid"), "descendant");
    // A clean reload replaces the editor; the old run must be retired
    // with it, not left to deliver into the fresh draft.
    app.apply_update(Update::Config {
        project: state.path().to_string_lossy().into_owned(),
        save: false,
        reply: Ok(json!({"toml": source, "path": "/global/antislop.toml"})),
    });
    assert!(
        app.discovery_runs.is_empty(),
        "reload must retire the slow run"
    );
    assert!(app.config_editor.as_ref().unwrap().discovery.is_none());
    wait_until_dead(child, "reload child");
    wait_until_dead(desc, "reload descendant");
    app.shutdown_discovery();
}
