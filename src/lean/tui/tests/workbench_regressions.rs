use super::*;

#[test]
fn numbered_tabs_and_global_agent_keys_respect_native_input_and_editors() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        reviewer_summary: Some("review".into()),
        ..Default::default()
    }];
    app.open_details("worker:t1".into());
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(app.diff.is_none());
    let tabs = workbench::tabs_for("worker:t1", true);
    assert_eq!(tabs.get(1), Some(&WorkbenchTab::Pty));
    assert!(!tabs.contains(&WorkbenchTab::Checks));
    for (index, tab) in tabs.iter().enumerate() {
        app.key(key_press(KeyCode::Char(char::from(b'1' + index as u8))));
        assert_eq!(app.navigation.presentation().tab, *tab);
    }
    app.key(key_press(KeyCode::Right));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    let input = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    app.key(key_press(KeyCode::Char('1')));
    assert!(
        matches!(input.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Key {event})) if event.code == KeyCode::Char('1'))
    );
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.details.as_ref().unwrap().key, "reviewer:t1");
    assert!(!app.native_focused());
    assert_eq!(
        workbench::tabs_for("reviewer:t1", true),
        [
            WorkbenchTab::Summary,
            WorkbenchTab::Pty,
            WorkbenchTab::Diff,
            WorkbenchTab::Conversation,
        ]
    );
    app.workbench_select_tab(WorkbenchTab::Checks);
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    app.workbench_select_tab(WorkbenchTab::Conversation);
    assert_eq!(
        app.details.as_ref().unwrap().content_tab(),
        Some(WorkbenchTab::Conversation)
    );
    app.details.as_mut().unwrap().searching = true;
    app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(app.details.as_ref().unwrap().key, "reviewer:t1");
    app.details.as_mut().unwrap().searching = false;
    for _ in 0..8 {
        app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    }
    assert_eq!(app.details.as_ref().unwrap().key, ORCHESTRATOR);
}

#[test]
fn wheel_over_session_tasks_stops_at_orchestrator_without_scrolling_content() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    }];
    app.open_details(ORCHESTRATOR.into());
    app.workbench_select_tab(WorkbenchTab::Conversation);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = app.workbench_areas.list;
    for _ in 0..20 {
        app.mouse(mouse_event(
            MouseEventKind::ScrollUp,
            area.x + 1,
            area.y + 2,
        ));
    }
    assert_eq!(app.details.as_ref().unwrap().key, ORCHESTRATOR);
    assert_eq!(app.details.as_ref().unwrap().scroll, 0);
    assert_eq!(app.offset, (0, 0));
}

#[test]
fn refreshed_results_keep_ready_layout_while_scrolling_until_content_changes() {
    let state = tempfile::tempdir().unwrap();
    let build = |suffix: &str| {
        let mut builder = document::Builder::new(state.path()).unwrap();
        builder
            .append("", |sink| {
                sink(&format!(
                    "{}\n{suffix}",
                    (0..80)
                        .map(|i| format!("result row {i}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                ))
            })
            .unwrap();
        builder.finish().unwrap()
    };
    let mut details = Details::new("worker:t1".into());
    let old = build("original");
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while old.viewport(80, 10, 0, false).unwrap().is_none() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    details.load_documents(std::collections::HashMap::from([(
        "result".into(),
        old.clone(),
    )]));
    for scroll in 1..40 {
        details.load_documents(std::collections::HashMap::from([(
            "result".into(),
            build("original"),
        )]));
        let current = &details.documents["result"];
        assert_eq!(
            current, &old,
            "reuse the ready document rather than flash a loading frame"
        );
        let page = current
            .viewport(80, 10, scroll, false)
            .unwrap()
            .expect("layout stays ready");
        assert_eq!(page.lines[0].1, format!("result row {scroll}"));
    }
    details.load_documents(std::collections::HashMap::from([(
        "result".into(),
        build("changed"),
    )]));
    assert_ne!(details.documents["result"], old);
}

#[test]
fn merged_agent_shortcuts_wait_for_modal_owner_and_keep_typed_tab_memory() {
    let mut app = test_app();
    app.view.tasks.push(view::TaskRow {
        id: "t1".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        reviewer_summary: Some("review".into()),
        ..Default::default()
    });
    app.open_details("worker:t1".into());
    app.workbench_select_tab(WorkbenchTab::Conversation);
    app.details.as_mut().unwrap().query = "saved 👩‍💻 é".into();
    app.details.as_mut().unwrap().scroll = 7;
    let input = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    app.show_help(Help::Details);
    let navigation = app.navigation.clone();
    for key in [
        key_press(KeyCode::Char('1')),
        event::KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT),
    ] {
        app.key(key);
    }
    app.paste("blocked");
    assert_eq!(app.navigation, navigation);
    assert!(input.try_recv().is_err());
    app.key(key_press(KeyCode::Esc));
    app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.details.as_ref().unwrap().key, "reviewer:t1");
    assert!(!app.native_focused());
    app.key(key_press(KeyCode::Char('1')));
    assert_eq!(
        app.details.as_ref().unwrap().content_tab(),
        Some(WorkbenchTab::Summary)
    );
    app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    app.workbench_select_tab(WorkbenchTab::Conversation);
    let details = app.details.as_ref().unwrap();
    assert_eq!(details.key, "worker:t1");
    assert_eq!(details.content_tab(), Some(WorkbenchTab::Conversation));
    assert_eq!(details.query, "saved 👩‍💻 é");
    assert_eq!(details.scroll, 7);
    app.input = InputBuffer::with_text("draft é 👩‍💻");
    app.workbench_select_tab(WorkbenchTab::Pty);
    app.details.as_mut().unwrap().query = "PTY query é 👩‍💻".into();
    let original = app.conversation.clone();
    app.open("other-pty-conversation".into());
    app.input = InputBuffer::with_text("other draft");
    app.open(original);
    assert_eq!(app.input.text, "draft é 👩‍💻");
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    assert_eq!(app.details.as_ref().unwrap().query, "PTY query é 👩‍💻");
    app.workbench_select_tab(WorkbenchTab::Conversation);
    assert_eq!(app.details.as_ref().unwrap().query, "saved 👩‍💻 é");
}

#[test]
fn merged_canvas_message_scroll_is_modal_and_conversation_scoped() {
    let mut app = test_app();
    app.conversation = "merge-session".into();
    app.set_focus(Focus::Graph);
    app.view.messages.push(view::MessageEntry {
        id: "long".into(),
        sent_at: None,
        sender: "user".into(),
        target: ORCHESTRATOR.into(),
        text: format!(
            "\x1b]52;c;hidden\x07# Heading\n{}\nCOMPLETE TAIL",
            "row 👩‍💻 é\n".repeat(80)
        ),
        state: "sent".into(),
        kind: "message".into(),
    });
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(
        app.inspector_messages
            .matches(&app.active_conversation_key(), ORCHESTRATOR)
    );
    let end = event::KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT);
    app.show_help(Help::Graph);
    app.key(end);
    app.key(key_press(KeyCode::Esc));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!terminal_text(&terminal).contains("COMPLETE TAIL"));
    let offset = app.offset;
    app.key(end);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text = terminal_text(&terminal);
    assert!(text.contains("COMPLETE TAIL"), "{text}");
    assert!(!text.contains("hidden"));
    assert_eq!(app.offset, offset);
    let original = app.conversation.clone();
    let replayed_messages = app.view.messages.clone();
    app.input = InputBuffer::with_text("draft 👩‍💻 é");
    app.open("another-merge-session".into());
    app.input = InputBuffer::with_text("other draft");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!terminal_text(&terminal).contains("COMPLETE TAIL"));
    app.open(original);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    // The poller replays conversation data; snapshots retain UI state only.
    app.view.messages = replayed_messages;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(terminal_text(&terminal).contains("COMPLETE TAIL"));
    assert_eq!(app.input.text, "draft 👩‍💻 é");
    for (width, height) in [(1, 1), (11, 4), (12, 5)] {
        let mut small = Terminal::new(TestBackend::new(width, height)).unwrap();
        small.draw(|frame| app.draw(frame)).unwrap();
    }
}

#[test]
fn inspector_scroll_is_scoped_to_the_daemon_of_a_same_id_conversation() {
    let states = [(); 2].map(|_| tempfile::tempdir().unwrap());
    let projects = [(); 2].map(|_| tempfile::tempdir().unwrap());
    let mut app = test_app();
    app.projects = states
        .iter()
        .zip(&projects)
        .map(|(state, project)| {
            workspace::ProjectConn::new(
                project.path().canonicalize().unwrap(),
                Client::at(state.path()),
            )
        })
        .collect();
    app.client = app.projects[0].client.clone();
    app.conversation = "same-id".into();
    let long_message = |name: &str| view::MessageEntry {
        id: "long".into(),
        sent_at: None,
        sender: "user".into(),
        target: ORCHESTRATOR.into(),
        text: format!("{name} HEAD\n\n{}\n{name} TAIL", "row\n\n".repeat(80)),
        state: "sent".into(),
        kind: "message".into(),
    };
    let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
    let mut screen = |app: &mut App| {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal_text(&terminal)
    };
    app.set_focus(Focus::Graph);
    app.view.messages.push(long_message("A"));
    screen(&mut app);
    app.key(event::KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT));
    assert!(screen(&mut app).contains("A TAIL"));
    let key_a = app.active_conversation_key();

    app.switch_project(1, Some("same-id".into()));
    app.set_focus(Focus::Graph);
    app.view.messages.push(long_message("B"));
    let text = screen(&mut app);
    assert!(
        text.contains("B HEAD") && !text.contains("B TAIL"),
        "{text}"
    );
    assert!(!app.inspector_messages.matches(&key_a, ORCHESTRATOR));
    app.key(event::KeyEvent::new(KeyCode::Home, KeyModifiers::SHIFT));

    app.switch_project(0, Some("same-id".into()));
    app.view.messages = vec![long_message("A")];
    assert!(screen(&mut app).contains("A TAIL"));
}

#[test]
fn reviewer_summary_reveals_the_selected_check_without_changing_typed_tab() {
    let mut app = test_app();
    app.view.tasks.push(view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    });
    app.open_details("reviewer:t1".into());
    app.workbench_select_tab(WorkbenchTab::Summary);
    app.details.as_mut().unwrap().load_task(serde_json::json!({
        "spec": {"id":"t1", "title":"Task", "kind":"analysis", "change_kind":"none", "goal":"Goal", "acceptance_criteria": (0..40).map(|i| serde_json::json!({"id":format!("C{i}"), "text":format!("criterion{i}")})).collect::<Vec<_>>()}
    }));
    let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    for _ in 0..20 {
        app.key(key_press(KeyCode::Down));
    }
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let details = app.details.as_ref().unwrap();
    assert_eq!(details.selected_check().as_deref(), Some("C19"));
    assert!(details.scroll > 0);
    assert!(!details.reveal_check);
    assert_eq!(details.content_tab(), Some(WorkbenchTab::Summary));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert!(terminal_text(&terminal).contains("criterion19"));
}

#[test]
fn graph_enter_follows_options_and_review_then_defaults_to_worker() {
    let mut app = test_app();
    app.view.tasks = vec![
        view::TaskRow {
            id: "options".into(),
            kind: "options".into(),
            status: "running".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "build".into(),
            depends_on: vec!["options".into()],
            reviewer_summary: Some("review".into()),
            ..Default::default()
        },
    ];
    app.view
        .task_meta
        .entry("options".into())
        .or_default()
        .options_for = Some("build".into());
    app.view.agents.insert(
        "worker:options".into(),
        view::Agent {
            running: true,
            ..Default::default()
        },
    );
    for (running, expected) in [
        (Some("worker:options"), "worker:options"),
        (Some("worker:build"), "worker:build"),
        (Some("reviewer:build"), "reviewer:build"),
        (None, "worker:build"),
    ] {
        for agent in app.view.agents.values_mut() {
            agent.running = false;
        }
        app.view.tasks[0].status = if running == Some("worker:options") {
            "running"
        } else {
            "complete"
        }
        .into();
        app.view.tasks[1].status = if running.is_some() {
            "running"
        } else {
            "complete"
        }
        .into();
        if let Some(key) = running {
            app.view.agents.entry(key.into()).or_default().running = true;
        }
        app.select_node("worker:build".into());
        app.key(key_press(KeyCode::Enter));
        assert_eq!(app.details.as_ref().unwrap().key, expected);
        assert_eq!(app.selected, "worker:build");
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
        assert_eq!(app.workbench_terminal_owner(), expected);
        app.key(key_press(KeyCode::Esc));
        assert_eq!(app.navigation.screen, Screen::Graph);
    }
}

#[test]
fn selecting_tasks_in_workbench_moves_and_reveals_the_graph_selection() {
    let mut app = test_app();
    app.view.tasks = vec![
        view::TaskRow {
            id: "t1".into(),
            title: "First task".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "t2".into(),
            title: "Keyboard task".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "t3".into(),
            title: "Mouse task".into(),
            reviewer_summary: Some("Review".into()),
            ..Default::default()
        },
    ];
    app.set_graph_filter(Some("First task".into()));
    app.select_node("worker:t1".into());
    app.open_details("worker:t1".into());
    app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.selected, "worker:t2");

    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = app.workbench_areas.list;
    let rows = workbench::sidebar(&app.view);
    let start = workbench::visible_start(&rows, &app.navigation.target, area.height);
    let reviewer = rows[start..]
        .iter()
        .take(usize::from(area.height))
        .position(|row| row.stage && row.key == "reviewer:t3")
        .unwrap() as u16;
    app.mouse(left_press(area.x, area.y + reviewer));
    assert_eq!(app.selected, "worker:t3");
    assert_eq!(app.selected_work_stage().as_deref(), Some("reviewer:t3"));
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.screen, Screen::Graph);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.selected, "worker:t3");
    assert_eq!(app.graph_revealed.as_deref(), Some("worker:t3"));
    assert!(terminal_text(&terminal).contains("Mouse task"));
    assert_eq!(app.graph_scope.query.as_deref(), Some("First task"));
    assert!(app.graph_for_key().node("worker:t3").unwrap().visible);

    app.open_details("reviewer:t2".into());
    assert_eq!(app.selected, "worker:t2", "reviewer has not started yet");
    app.open_details("conversation".into());
    assert_eq!(app.selected, "worker:t2");
}

#[test]
fn pty_tab_owns_the_terminal_and_summary_keeps_the_full_content_area() {
    let mut app = test_app();
    app.view.tasks.push(view::TaskRow {
        id: "t1".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..Default::default()
    });
    let mut known_diff = DiffView::new("t1".into());
    known_diff.load(Ok(serde_json::json!({"files":[{
        "path":"a.rs", "status":"modified", "added":1, "removed":0,
        "binary":false, "lines":[]
    }]})));
    app.diff_states.insert(
        (app.active_conversation_key(), "worker:t1".into()),
        known_diff,
    );
    for (width, height) in [(160, 50), (80, 24), (12, 5)] {
        app.open_details("worker:t1".into());
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
        assert!(app.diff.is_none());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
        assert!(app.diff.is_none());
        assert!(app.workbench_areas.terminal.is_empty());
        assert!(!app.workbench_areas.split);
        let summary_tabs = app.workbench_tabs.clone();
        app.workbench_select_tab(WorkbenchTab::Pty);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        if height > 5 {
            assert!(!app.workbench_areas.terminal.is_empty());
            assert_eq!(app.workbench_areas.content.height, 3);
            assert_eq!(
                app.workbench_tabs, summary_tabs,
                "entering PTY must keep the tab bar at the exact same position ({width}x{height})"
            );
            let tab_y = app.workbench_tabs[0].0.y + 1;
            let content = app.workbench_areas.content;
            let buffer = terminal.backend().buffer();
            let row_text = |y| {
                (content.x..content.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(
                row_text(tab_y - 1).trim().is_empty(),
                "expected empty line above tab bar on PTY tab ({width}x{height})"
            );
            assert!(
                row_text(tab_y + 1).trim().is_empty(),
                "expected empty line below tab bar on PTY tab ({width}x{height})"
            );
        } else {
            assert!(app.workbench_areas.content.height <= 1);
        }
        if width >= 80 {
            assert!(terminal_text(&terminal).contains("PTY"));
            let native = app.details.as_ref().unwrap().native_areas[0];
            assert_eq!(native.top(), app.workbench_areas.terminal.top());
            assert_eq!(native.bottom() + 1, app.workbench_areas.terminal.bottom());
        }
        app.workbench_select_tab(WorkbenchTab::Summary);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.details.as_ref().unwrap().native_areas[0].is_empty());
        assert!(!app.native_focused());
    }
}

fn workbench_of_two_tasks() -> App {
    let mut app = test_app();
    app.view.tasks = ["t1", "t2"]
        .map(|id| view::TaskRow {
            id: id.into(),
            uuid: Some(format!("uuid-{id}")),
            title: format!("Task {id}"),
            ..Default::default()
        })
        .into();
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().task_uuid = Some("uuid-t1".into());
    app
}

#[test]
fn a_terminal_that_has_the_keys_says_so_and_says_whose_it_is() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        for (width, height) in [(160, 50), (80, 24)] {
            let mut app = workbench_of_two_tasks();
            app.key(key_press(KeyCode::Char('2')));
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut shown = |app: &mut App| {
                let frame = terminal.draw(|frame| app.draw_with_theme(frame, &theme));
                let buffer = frame.unwrap().buffer.clone();
                let area = app.workbench_areas.terminal;
                let bar = buffer[(area.x, area.y)].symbol().to_owned();
                let band = buffer[(area.x, area.bottom() - 1)].modifier;
                let band = band.contains(Modifier::REVERSED);
                (terminal_text(&terminal), bar, band)
            };

            let (idle, bar, band) = shown(&mut app);
            assert!(idle.contains("t focus terminal") && idle.contains("i type"));
            assert!(bar == " " && !band, "{width}x{height}: {bar:?}");

            app.key(key_press(KeyCode::Char('t')));
            assert!(app.native_focused());
            let (typing, bar, band) = shown(&mut app);
            assert!(typing.contains("Typing to t1 worker"), "{typing}");
            assert!(typing.contains("Your keys go to t1 worker"), "{typing}");
            assert!(typing.contains("Esc can stop the agent"), "{typing}");
            assert!(!typing.contains("i type"), "{typing}");
            assert!(bar == theme.glyphs().bar && band, "{width}x{height}");

            app.key(key_ctrl(']'));
            let (left, bar, band) = shown(&mut app);
            assert!(!left.contains("Typing to") && left.contains("i type"));
            assert!(bar == " " && !band, "{width}x{height}: {bar:?}");
        }
    }
}

#[test]
fn the_bottom_row_offers_tab_and_the_pin_only_where_they_do_something() {
    let mut app = workbench_of_two_tasks();
    let drawn = |app: &mut App, height| terminal_text(&drawn_app(app, 200, height));
    let reversed_rows = |app: &mut App| {
        let buffer = drawn_app(app, 200, 50).backend().buffer().clone();
        let list = app.workbench_areas.list;
        let rows = (list.y..list.bottom()).filter(|&y| {
            let modifier = buffer[(list.x, y)].modifier;
            modifier.contains(Modifier::REVERSED)
        });
        rows.count()
    };
    let screen = drawn(&mut app, 50);
    assert!(screen.contains("tab to agents"), "{screen}");
    assert!(!screen.contains("P pin") && !screen.contains("P · "));
    assert_eq!(reversed_rows(&mut app), 0);

    app.key(key_press(KeyCode::Tab));
    assert!(drawn(&mut app, 50).contains("tab to content"));
    assert_eq!(
        reversed_rows(&mut app),
        1,
        "the list shows that it has the keys"
    );
    app.key(key_press(KeyCode::Tab));
    assert_eq!(reversed_rows(&mut app), 0);

    app.key(key_press(KeyCode::Char('b')));
    assert!(!drawn(&mut app, 50).contains("tab to"));
    app.key(key_press(KeyCode::Char('b')));

    app.toggle_split_view();
    let screen = drawn(&mut app, 50);
    assert!(screen.contains("P pin terminal"), "{screen}");
    assert!(screen.contains("P · keep it while you browse"), "{screen}");
    app.key(key_press(KeyCode::Char('P')));
    app.open_details("worker:t2".into());
    let screen = drawn(&mut app, 50);
    assert!(screen.contains("P unpin terminal"), "{screen}");
    assert!(screen.contains("TERMINAL PINNED TO"), "{screen}");
    assert!(screen.contains("Task t1 / worker"), "{screen}");
}

#[test]
fn a_comment_on_an_agent_names_the_orchestrator_as_its_reader() {
    let mut app = workbench_of_two_tasks();
    app.key(key_press(KeyCode::Char('c')));
    let screen = terminal_text(&drawn_app(&mut app, 120, 40));
    assert!(
        screen.contains("for the orchestrator to decide on:"),
        "{screen}"
    );
    app.editor = Some(Editor::new("diff:t1:src/a.rs:2", InputBuffer::new()));
    let screen = terminal_text(&drawn_app(&mut app, 120, 40));
    assert!(!screen.contains("orchestrator to decide"), "{screen}");
}
