use super::details::Composer;
use super::input_owner::{InputKind, InputOwner};
use super::*;
use ratatui::buffer::Buffer;
use ratatui::{Terminal, backend::TestBackend};

#[test]
fn ascii_replaces_box_drawing_marks_and_letters() {
    let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 1));
    buffer.set_string(0, 0, "╭─✓ ąębć 漢", Style::default());
    in_ascii(&mut buffer);
    let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
    assert_eq!(text, "+-+ aebc ?  ");
}

#[test]
fn rgb_falls_back_to_the_nearest_256_color() {
    assert_eq!(nearest_indexed(0, 0, 0), 16);
    assert_eq!(nearest_indexed(255, 255, 255), 231);
    assert_eq!(nearest_indexed(0xFF, 0x00, 0x00), 196);
    // Ayu's near-black background lands on the gray ramp, not the cube.
    assert!((232..=235).contains(&nearest_indexed(0x0B, 0x0E, 0x14)));
    let mut buffer = Buffer::empty(Rect::new(0, 0, 1, 1));
    buffer.set_string(
        0,
        0,
        "a",
        Style::default().fg(Color::Rgb(255, 0, 0)).bg(Color::Red),
    );
    to_indexed_colors(&mut buffer);
    assert_eq!(buffer.content[0].fg, Color::Indexed(196));
    assert_eq!(buffer.content[0].bg, Color::Red);
}

#[test]
fn without_color_keeps_dim_and_reversed_as_modifiers() {
    let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 1));
    buffer.set_string(0, 0, "a", dim());
    buffer.set_string(1, 0, "b", Style::default().fg(Color::Red).bg(Color::Blue));
    buffer.set_string(2, 0, "c", Style::default().add_modifier(Modifier::REVERSED));
    without_color(&mut buffer);
    assert!(
        buffer
            .content
            .iter()
            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
    );
    assert!(buffer.content[0].modifier.contains(Modifier::DIM));
    assert!(!buffer.content[1].modifier.contains(Modifier::DIM));
    assert!(buffer.content[2].modifier.contains(Modifier::REVERSED));
}

#[test]
fn shared_surface_palette_and_panel_geometry_follow_d3_bounds() {
    assert_eq!(theme::ayu::BG, Color::Rgb(0x10, 0x16, 0x19));
    assert_eq!(theme::ayu::PANEL, Color::Rgb(0x19, 0x22, 0x26));
    assert_eq!(theme::ayu::SELECTION, Color::Rgb(0x2A, 0x3C, 0x40));
    assert_eq!(theme::ayu::RAISED, Color::Rgb(0x22, 0x30, 0x35));
    assert_eq!(theme::ayu::FG, Color::Rgb(0xE7, 0xED, 0xEB));
    assert_eq!(theme::ayu::DIM, Color::Rgb(0xA1, 0xB1, 0xB3));
    assert_eq!(theme::ayu::CYAN, Color::Rgb(0xA4, 0xDF, 0xCC));
    assert_eq!(theme::ayu::GOLD, Color::Rgb(0xE9, 0xC5, 0x93));
    assert_eq!(
        panel_area(Rect::new(0, 0, 12, 5), 84),
        Rect::new(0, 0, 12, 5)
    );
    let form = panel_area(Rect::new(0, 0, 120, 40), 84);
    assert_eq!(form.width, 84);
    assert_eq!(form.x, 18);
    assert_eq!(form.y, 4);
    assert_eq!(form.height, 32);
    let list = list_area(Rect::new(0, 0, 120, 40));
    assert_eq!(list.width, 72);
    assert_eq!(list.x, 24);
    assert_eq!(list.y, 4);
}

#[test]
fn ctrl_t_cycles_delivery_while_details_composer_is_editing() {
    let mut app = test_app();
    let mut details = Details::new("worker:t1".into());
    details.editing = true;
    app.details = Some(details);
    let draft_key = app.details.as_ref().unwrap().composer_key();
    app.details
        .as_ref()
        .unwrap()
        .drafts
        .borrow_mut()
        .entry(draft_key)
        .or_default();

    app.key(key_ctrl('t'));

    let details = app.details.as_ref().unwrap();
    let composer = details.drafts.borrow();
    assert_eq!(
        composer.values().next().unwrap().mode,
        crate::lean::store::Delivery::Steer
    );
    assert_eq!(app.navigation.screen, Screen::Graph);
}

#[test]
fn compose_key_opens_the_shared_composer_without_changing_its_session_draft() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("keep this draft 👩‍💻");

    app.key(key_press(KeyCode::Char('i')));

    assert_eq!(app.input.text, "keep this draft 👩‍💻");
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    assert_eq!(app.navigation.target, WorkbenchTarget::Session);
}

#[test]
fn failed_agent_send_keeps_its_draft_error_and_retry_identity() {
    let mut app = App::test_app();
    let (updates_sender, updates) = update_channel(8);
    app.updates = updates_sender;
    let mut details = Details::new("worker:task-key".into());
    details.bind(app.active_conversation_key());
    details.task_uuid = Some("task-uuid".into());
    details.task = Some(serde_json::json!({"id":"task-uuid", "round":3}));
    let key = details.composer_key();
    app.agent_drafts = details.drafts.clone();
    app.agent_drafts
        .borrow_mut()
        .entry(key.clone())
        .or_default()
        .input = InputBuffer::with_text("retry this agent message");
    app.details = Some(details);

    app.submit_agent_message();
    let Update::AgentMessage {
        operation,
        result: Err(error),
        ..
    } = updates
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap()
    else {
        panic!("the unavailable daemon must report the raw send failure");
    };
    assert!(!error.is_empty());
    app.apply_update(Update::AgentMessage {
        conversation: key.0.clone(),
        recipient: key.1.clone(),
        operation: operation.clone(),
        text: "retry this agent message".into(),
        result: Err(error),
    });
    {
        let drafts = app.agent_drafts.borrow();
        let composer = &drafts[&key];
        assert!(!composer.sending);
        assert_eq!(composer.input.text, "retry this agent message");
        assert_eq!(composer.operation.as_deref(), Some(operation.as_str()));
        assert!(composer.error.is_some());
    }

    app.submit_agent_message();
    let Update::AgentMessage {
        operation: retry_operation,
        result: Err(_),
        ..
    } = updates
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap()
    else {
        panic!("the retry must still report its send failure");
    };
    assert_eq!(retry_operation, operation);
}

#[test]
fn image_file_drop_is_an_attachment_and_removal_preserves_the_text_draft() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("wireframe.png");
    std::fs::write(&image, crate::lean::content::valid_png_fixture()).unwrap();
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("please inspect");
    app.paste(&image.to_string_lossy());
    assert_eq!(app.input.text, "please inspect");
    assert_eq!(
        app.image_drafts[&app.active_conversation_key()],
        vec![image.clone()]
    );
    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT));
    assert_eq!(app.input.text, "please inspect");
    assert!(
        app.image_drafts
            .get(&app.active_conversation_key())
            .is_none_or(Vec::is_empty)
    );
}

#[test]
fn pasted_prose_ending_in_an_image_filename_remains_chat_text() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let pasted = "the mockup is in screenshot.png";

    app.paste(pasted);

    assert_eq!(app.input.text, pasted);
    assert!(
        app.image_drafts
            .get(&app.active_conversation_key())
            .is_none_or(Vec::is_empty)
    );
}

#[test]
fn multiline_prose_with_an_image_path_remains_chat_text() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("wireframe.png");
    std::fs::write(&image, crate::lean::content::valid_png_fixture()).unwrap();
    let pasted = format!("Please review this draft:\n{}", image.display());
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;

    app.paste(&pasted);

    assert_eq!(app.input.text, pasted);
    assert!(
        app.image_drafts
            .get(&app.active_conversation_key())
            .is_none_or(Vec::is_empty)
    );
}

#[test]
fn invalid_image_drop_reports_error_without_replacing_unsent_text() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("broken.png");
    std::fs::write(&image, b"plain text").unwrap();
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("keep this draft");
    app.paste(&image.to_string_lossy());
    assert_eq!(app.input.text, "keep this draft");
    assert!(
        app.image_drafts
            .get(&app.active_conversation_key())
            .is_none_or(Vec::is_empty)
    );
    assert!(
        app.notice
            .as_deref()
            .unwrap()
            .contains("unsupported or invalid image attachment")
    );
}

#[test]
fn missing_image_file_uri_reports_error_without_replacing_unsent_text() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("preserve this draft");

    app.paste("file:///definitely/missing/attachment.png");

    assert_eq!(app.input.text, "preserve this draft");
    assert!(
        app.image_drafts
            .get(&app.active_conversation_key())
            .is_none_or(Vec::is_empty)
    );
    assert!(
        app.notice
            .as_deref()
            .unwrap()
            .contains("Image attachment failed")
    );
}

#[test]
fn multiple_dropped_file_uris_attach_as_a_batch() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first image.png");
    let second = directory.path().join("second.png");
    std::fs::write(&first, crate::lean::content::valid_png_fixture()).unwrap();
    std::fs::write(&second, crate::lean::content::valid_png_fixture()).unwrap();
    let first_uri = first.to_string_lossy().replace(' ', "%20");
    let pasted = format!("file://{first_uri}\n{}", second.display());
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("keep my text");
    app.paste(&pasted);
    assert_eq!(app.input.text, "keep my text");
    assert_eq!(
        app.image_drafts[&app.active_conversation_key()],
        vec![first, second]
    );
}

#[test]
fn graph_enter_expands_compacts_and_transfers_the_only_expanded_card() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.graph_viewport = Some((120, 48));
    app.view.tasks = vec![
        view::TaskRow {
            id: "t1".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "t2".into(),
            depends_on: vec!["t1".into()],
            ..Default::default()
        },
    ];
    app.selected = "worker:t1".into();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("worker:t1".into())
    );
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
    assert!(app.graph_expanded.is_none());
    app.key(key_press(KeyCode::Down));
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert_eq!(app.selected, "worker:t1");
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.key(key_press(KeyCode::Esc));
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.screen, Screen::Graph);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.native_views.is_empty());
    assert!(app.graph_card_area.is_none());
    app.key(key_press(KeyCode::Down));
    assert_ne!(app.selected, "worker:t1");
    let second = app.selected.clone();
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent(second.clone())
    );
    assert_eq!(app.details.as_ref().unwrap().key, second);
    assert!(app.graph_expanded.is_none());
}

#[test]
fn expanded_card_keeps_one_round_across_tabs_and_never_attaches_historical_pty() {
    let state = tempfile::tempdir().unwrap();
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.graph_viewport = Some((100, 28));
    app.selected = "worker:t1".into();
    app.view.plan = Some("plan".into());
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "current round two".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        round: 2,
        ..Default::default()
    }];
    app.key(key_press(KeyCode::Enter));
    app.workbench_select_tab(WorkbenchTab::Summary);
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.workbench_terminal_owner(), "worker:t1");
    let mut details = Details::new("worker:t1".into());
    details.available_rounds = vec![1, 2];
    details.task = Some(serde_json::json!({
        "round": 2,
        "title": "current round two",
        "status": "complete",
        "_rounds": [{"round": 1}, {"round": 2}]
    }));
    app.details = Some(details);

    // The Workbench key path selects a retained round and fetches its snapshot.
    app.key(key_press(KeyCode::Char(',')));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
    let details = app.details.as_mut().unwrap();
    details.task = Some(serde_json::json!({
        "round": 1,
        "title": "retained round one details",
        "spec": {"goal":"retained round one goal"},
        "status": "complete",
        "_rounds": [{"round": 1}, {"round": 2}]
    }));
    details
        .documents
        .insert("result".into(), result_for_test(state.path()));

    app.view.tasks[0].title = "updated live title".into();
    app.view.tasks[0].status = "failed".into();
    app.view.tasks[0].round = 3;
    for (color, ascii) in [(true, false), (true, true), (false, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let hero = app.details.as_ref().unwrap().hero(&app.view, &theme);
        let identity = hero[0].to_string();
        assert!(identity.contains("Round 1"));
        assert!(identity.contains("retained round one details"));
        assert!(!identity.contains("updated live title"));
        assert!(!identity.contains("failed"));
        assert!(identity.contains(theme.glyphs().dot));
        assert_eq!(
            hero[0].spans.last().unwrap().style,
            theme.status("complete")
        );
        if ascii {
            assert!(!identity.contains('·'));
        }
    }

    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    for (tab, expected) in [
        (WorkbenchTab::Summary, "retained round one goal"),
        (WorkbenchTab::Pty, "Historical PTY is read-only"),
        (WorkbenchTab::Conversation, "result for retained round one"),
        (WorkbenchTab::Diff, "No historical diff is retained"),
    ] {
        for _ in 0..workbench::tabs_for("worker:t1", true).len() {
            if app.navigation.presentation().tab == tab {
                break;
            }
            app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        }
        assert_eq!(app.navigation.presentation().tab, tab);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        if tab == WorkbenchTab::Conversation {
            // The disk-backed document builds its line index asynchronously.
            let deadline = std::time::Instant::now() + Duration::from_secs(120);
            while std::time::Instant::now() < deadline {
                terminal.draw(|frame| app.draw(frame)).unwrap();
                let text = terminal_text(&terminal);
                if text.contains(expected) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
        assert!(
            terminal_text(&terminal).contains(expected),
            "tab {tab:?}: {}",
            terminal_text(&terminal)
        );
        assert_eq!(app.navigation.presentation().round, Some(1));
        assert_eq!(app.workbench_terminal_owner(), "worker:t1");
        assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
        if matches!(tab, WorkbenchTab::Summary | WorkbenchTab::Conversation) {
            assert_eq!(app.details.as_ref().unwrap().available_rounds, vec![1, 2]);
        }
        {
            app.key(key_press(KeyCode::Tab));
            app.key(key_press(KeyCode::Char('t')));
            assert!(!app.native_focused());
            app.native_send(crate::lean::terminal::Input::Key {
                event: key_press(KeyCode::Char('x')),
            });
            assert!(
                app.native_views.is_empty(),
                "historical PTY must not attach a process"
            );
        }
        app.key(key_press(KeyCode::Tab));
        app.workbench_select_tab(tab);
        if tab == WorkbenchTab::Diff {
            app.key(key_press(KeyCode::Char('c')));
            assert!(
                app.editor.is_none(),
                "a missing historical diff cannot receive a comment"
            );
            assert!(
                app.notice
                    .as_deref()
                    .unwrap()
                    .contains("No historical diff")
            );
        }
    }

    // A new live round does not dislodge the historical selection. Advancing
    // through the newest retained round returns to follow mode.
    app.view.tasks[0].round = 3;
    app.key(key_press(KeyCode::Char('.')));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(2));
    assert_eq!(app.navigation.presentation().round, Some(2));
    app.key(key_press(KeyCode::Char('.')));
    assert_eq!(app.details.as_ref().unwrap().selected_round, None);
}

#[test]
fn workbench_historical_diff_does_not_render_the_current_diff() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.navigation.focus = NavigationFocus::WorkbenchContent;
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Diff);
    let mut details = Details::new("worker:t1".into());
    details.selected_round = Some(1);
    app.details = Some(details);

    let mut diff = DiffView::new("t1".into());
    diff.load(Ok(serde_json::json!({
        "files": [{
            "path": "src/current.rs",
            "old_path": null,
            "status": "modified",
            "added": 1,
            "removed": 0,
            "binary": false,
            "lines": [{"kind": "context", "old": 1, "new": 1, "text": "CURRENT_DIFF_MUST_NOT_APPEAR"}]
        }]
    })));
    app.diff = Some(diff);

    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let rendered = terminal_text(&terminal);
    assert!(rendered.contains("No historical diff is retained for this round."));
    assert!(app.workbench_areas.terminal.is_empty());
    assert!(!rendered.contains("CURRENT_DIFF_MUST_NOT_APPEAR"));
    app.key(key_press(KeyCode::Char('c')));
    assert!(app.editor.is_none());
    assert!(
        app.notice
            .as_deref()
            .unwrap()
            .contains("No historical diff")
    );
    for key in [KeyCode::Char('r'), KeyCode::Char('V')] {
        app.notice = None;
        let request_id = app.diff_request_id;
        app.key(key_press(key));
        assert_eq!(app.diff_request_id, request_id);
        assert_eq!(
            app.notice.as_deref(),
            Some("No historical diff is retained for the selected round.")
        );
    }
}

#[test]
fn historical_diff_selection_matches_the_target_on_each_surface() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    let mut details = Details::new("worker:t1".into());
    details.selected_round = Some(1);
    app.details = Some(details);
    app.diff = Some(DiffView::new("t1".into()));
    assert!(app.historical_diff_selected());

    app.diff = Some(DiffView::new("t2".into()));
    assert!(!app.historical_diff_selected());
    app.diff = Some(DiffView::new("t1".into()));

    // The merged graph layout uses tab index 2 for Diff after removing PTY.
    app.graph_expanded = Some("worker:t1".into());
    app.graph_tab = 2;
    assert!(app.historical_diff_selected());
    app.graph_expanded = Some("worker:t2".into());
    assert!(!app.historical_diff_selected());
}

fn result_for_test(state: &std::path::Path) -> document::Document {
    let mut result = document::Builder::new(state).unwrap();
    result
        .append("", |sink| sink("result for retained round one"))
        .unwrap();
    result.finish().unwrap()
}

pub(super) fn terminal_text(terminal: &Terminal<TestBackend>) -> String {
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

fn graph_layout_rebuild_count(app: &App) -> usize {
    let cache = &app.graph_layout_cache as *const _ as usize;
    super::GRAPH_LAYOUT_REBUILDS
        .with(|counts| counts.borrow().get(&cache).copied().unwrap_or_default())
}

#[test]
fn clicking_now_focuses_and_scrolls_to_active_agent() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.view.tasks = (0..12)
        .map(|index| view::TaskRow {
            id: format!("t{index}"),
            title: format!("Task {index}"),
            status: if index == 11 { "working" } else { "proposed" }.into(),
            ..Default::default()
        })
        .collect();
    // Whoever looks at a card is not taken elsewhere before the click.
    app.select_node(ORCHESTRATOR.into());
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let now = app.now_area.expect("activity status rendered");
    let initial_offset = app.offset;
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: now.x + 1,
        row: now.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected, "worker:t11");
    assert_eq!(app.navigation.background_focus, Focus::Graph);

    terminal.draw(|frame| app.draw(frame)).unwrap();
    let scope = app.graph_scope_with_exception();
    let graph = Graph::new_with_viewport(
        &app.view,
        &scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let target = graph.node("worker:t11").expect("target card exists");
    assert!(
        target.visible,
        "the clicked target overrides the active filter"
    );
    let (width, height) = app.graph_viewport.unwrap();
    assert_ne!(
        app.offset, initial_offset,
        "the distant target pans into view"
    );
    assert!(target.x >= app.offset.0 && target.x < app.offset.0 + width);
    assert!(target.y >= app.offset.1 && target.y < app.offset.1 + height);
    assert!(!app.sending);
}

#[test]
fn graph_chat_focus_shows_its_draft_and_a_paused_turn_is_not_working() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "working".into(),
        ..Default::default()
    }];
    app.selected = "worker:t1".into();
    app.set_focus(Focus::Chat);
    let shown = |app: &mut App, width, height| {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|cell| cell.symbol()).collect::<String>()
    };
    let empty = shown(&mut app, 120, 40);
    assert!(empty.contains("Give direction"), "{empty}");
    assert!(empty.contains("Worker · working"), "{empty}");

    app.enter_composer();
    app.input = InputBuffer::with_text("zażółć 👩‍💻");
    for (width, height) in [(120, 40), (40, 12), (12, 5)] {
        let drafted = shown(&mut app, width, height);
        assert!(drafted.contains("zażó"), "{width}x{height}: {drafted}");
        assert!(!drafted.contains("Give direction"), "{drafted}");
    }
    // Moving to the graph keeps the draft for later and hides the editor.
    app.set_focus(Focus::Graph);
    let away = shown(&mut app, 120, 40);
    assert!(away.contains("Give direction"), "{away}");
    assert_eq!(app.input.text, "zażółć 👩‍💻");

    app.view.paused = true;
    let paused = shown(&mut app, 120, 40);
    assert!(paused.contains("Worker · paused"), "{paused}");
    assert!(!paused.contains("Worker · working"), "{paused}");

    app.view.paused = false;
    app.view.tasks[0].status = "needs_user".into();
    let blocked = shown(&mut app, 120, 40);
    assert!(blocked.contains("! Worker · needs decision"), "{blocked}");
    assert!(!blocked.contains("Worker · failed"), "{blocked}");

    // On a shared unit, each stage uses its own task status rather than the
    // selected stage's task status.
    app.view.tasks.insert(
        0,
        view::TaskRow {
            id: "opt".into(),
            kind: "options".into(),
            status: "failed".into(),
            ..Default::default()
        },
    );
    app.view.tasks[1].depends_on.push("opt".into());
    app.view.task_meta.insert(
        "opt".into(),
        view::TaskMeta {
            options_for: Some("t1".into()),
            ..Default::default()
        },
    );
    app.generation += 1;
    let shared = shown(&mut app, 120, 40);
    assert!(shared.contains("! Worker · needs decision"), "{shared}");
    assert!(shared.contains("Options · failed"), "{shared}");
    assert!(!shared.contains("Options · needs decision"), "{shared}");
}

#[test]
fn now_click_mapping_contains_only_the_rows_shown_in_the_bar() {
    let mut app = test_app();
    app.view.tasks = (0..12)
        .map(|index| view::TaskRow {
            id: format!("t{index}"),
            status: "working".into(),
            ..Default::default()
        })
        .collect();
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let now = app.now_area.expect("activity status rendered");
    assert_eq!(app.now_click_targets.len(), 1);

    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: now.x + 1,
        row: now.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected, "worker:t0");
    assert_eq!(app.navigation.background_focus, Focus::Graph);
}

#[test]
fn clicking_now_keeps_an_already_visible_agent_in_view() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "working".into(),
        ..Default::default()
    }];
    app.selected = "worker:t1".into();
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let initial_offset = app.offset;
    let initial_revision = app.view.layout_revision;
    let initial_scope = app.graph_scope_with_exception();
    let initial_rebuild_count = graph_layout_rebuild_count(&app);
    let now = app.now_area.expect("activity status rendered");
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: now.x + 1,
        row: now.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected, "worker:t1");
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    assert!(app.graph_visibility_exception.is_none());
    assert_eq!(app.view.layout_revision, initial_revision);
    assert_eq!(app.graph_scope_with_exception(), initial_scope);
    assert_eq!(
        app.now_click_targets[0],
        Some(("worker:t1".into(), true)),
        "the row mapping retains the cached layout visibility"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.offset, initial_offset);
    assert_eq!(
        graph_layout_rebuild_count(&app),
        initial_rebuild_count,
        "rendering after the click reuses the layout for the unchanged model and scope"
    );
}

#[test]
fn clicking_now_temporarily_exposes_a_filtered_agent() {
    let mut app = test_app();
    app.view.tasks = (0..12)
        .map(|index| view::TaskRow {
            id: format!("t{index}"),
            status: if index == 0 { "working" } else { "proposed" }.into(),
            ..Default::default()
        })
        .collect();
    app.selected = "worker:t0".into();
    app.graph_scope.query = Some("does-not-match".into());
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let now = app.now_area.expect("activity status rendered");
    let initial_offset = app.offset;
    app.graph_revealed = Some("worker:t1".into());
    app.set_focus(Focus::Chat);
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: now.x + 1,
        row: now.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected, "worker:t0");
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    assert_eq!(
        app.offset, initial_offset,
        "an already visible target stays put"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(
        app.offset.1, 0,
        "the selected target is brought back into view"
    );
    let scope = app.graph_scope_with_exception();
    let graph = Graph::new_with_viewport(
        &app.view,
        &scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    assert!(graph.node("worker:t0").is_some_and(|node| node.visible));
    assert_eq!(app.graph_scope.query.as_deref(), Some("does-not-match"));
}

#[test]
fn clicking_now_without_an_active_agent_leaves_graph_state_unchanged() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "waiting".into(),
        ..Default::default()
    }];
    app.selected = "worker:t1".into();
    app.offset = (3, 4);
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let now = app.now_area.expect("activity status rendered");
    let graph_state = (
        app.selected.clone(),
        app.offset,
        app.navigation.background_focus,
    );
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: now.x + 1,
        row: now.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        (
            app.selected.clone(),
            app.offset,
            app.navigation.background_focus
        ),
        graph_state
    );
    assert!(app.graph_visibility_exception.is_none());
}

#[test]
fn keyboard_graph_filter_change_clears_now_visibility_exception() {
    let mut app = test_app();
    app.graph_visibility_exception = Some("worker:t1".into());
    app.selected = "worker:t1".into();
    app.graph_scope.query = Some("does-not-match".into());
    app.graph_filters = Some(Default::default());

    for _ in 0..4 {
        app.key(key_press(KeyCode::Down));
    }
    app.key(key_press(KeyCode::Enter));

    assert!(app.graph_visibility_exception.is_none());
    assert_eq!(app.graph_scope.query.as_deref(), Some("does-not-match"));
    assert!(app.graph_scope.states.contains(&graph::Health::ALL[0]));
}

#[test]
fn pointer_graph_filter_change_clears_now_visibility_exception() {
    let mut app = test_app();
    app.graph_visibility_exception = Some("worker:t1".into());
    app.selected = "worker:t1".into();
    app.graph_scope.query = Some("does-not-match".into());
    app.graph_filters = Some(Default::default());
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();

    let provider_count = graph::providers(&app.view).len() as u16;
    let row_count = 4 + graph::Health::ALL.len() as u16 + provider_count;
    let wanted = row_count + 9;
    let boxed_y = (24_u16.saturating_sub(wanted.min(24))) / 2;
    let state_row_y = boxed_y + 8;
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 30,
        row: state_row_y,
        modifiers: KeyModifiers::NONE,
    });

    assert!(app.graph_visibility_exception.is_none());
    assert_eq!(app.graph_scope.query.as_deref(), Some("does-not-match"));
    assert!(app.graph_scope.states.contains(&graph::Health::ALL[0]));
}

#[test]
fn embedded_diff_keeps_graph_tabs_and_selection_navigation_available() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..Default::default()
    }];
    app.selected = "worker:t1".into();
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    app.open_diff("worker:t1");
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Diff);
    assert!(app.diff.is_some());
    app.key(key_press(KeyCode::Up));
    app.key(key_press(KeyCode::Down));
    assert_eq!(app.selected, "worker:t1");
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    for expected in [
        WorkbenchTab::Conversation,
        WorkbenchTab::Summary,
        WorkbenchTab::Pty,
        WorkbenchTab::Diff,
    ] {
        app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        assert_eq!(app.navigation.presentation().tab, expected);
        assert_eq!(app.diff.is_some(), expected == WorkbenchTab::Diff);
        assert_eq!(
            app.navigation.target,
            WorkbenchTarget::Agent("worker:t1".into())
        );
        assert_eq!(app.selected, "worker:t1");
        terminal.draw(|frame| app.draw(frame)).unwrap();
    }
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    app.view.tasks[0].change_kind = crate::lean::tasks::ChangeKind::None;
    app.key(event::KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    assert!(
        app.diff.is_none(),
        "a task without delivery has no Diff tab"
    );
    app.key(key_press(KeyCode::Esc));
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert_eq!(app.selected, "worker:t1");
    assert!(app.graph_expanded.is_none());
}

#[test]
fn code_task_card_offers_diff_and_brackets_walk_its_files() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.graph_viewport = Some((120, 48));
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "Diff task title".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..Default::default()
    }];
    app.view.session_branch = Some("diff/test-branch".into());
    app.selected = "worker:t1".into();
    app.key(key_press(KeyCode::Enter));
    assert_eq!(
        app.navigation.presentation().tab,
        WorkbenchTab::Summary,
        "code tasks start on Summary"
    );
    assert!(app.diff.is_none());
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    app.open_diff("worker:t1");
    let file = |path: &str| {
        serde_json::json!({
            "path": path, "old_path": null, "status": "modified",
            "added": 1, "removed": 0, "binary": false,
            "lines": [{"kind": "context", "old": 1, "new": 1, "text": "x"}],
        })
    };
    app.diff
        .as_mut()
        .expect("the Diff tab opens the DiffView")
        .load(Ok(serde_json::json!({
            "base":"0123456789abcdef",
            "head":"fedcba9876543210",
            "files":[file("a.rs"), file("b.rs")]
        })));
    let target = |app: &App| app.diff.as_ref().and_then(|diff| diff.target());
    assert_eq!(target(&app).as_deref(), Some("diff:t1:a.rs:1"));
    app.key(key_press(KeyCode::Char(']')));
    assert_eq!(target(&app).as_deref(), Some("diff:t1:b.rs:1"));
    app.key(key_press(KeyCode::Char('[')));
    assert_eq!(target(&app).as_deref(), Some("diff:t1:a.rs:1"));
    assert_eq!(
        app.navigation.presentation().tab,
        WorkbenchTab::Diff,
        "file keys keep the Diff tab open"
    );
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("worker:t1".into())
    );
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &Theme::new(true, false)))
        .unwrap();
    assert!(terminal_text(&terminal).contains("a.rs"));
    let panel = app.workbench_areas.content;
    let (diff_tab, _) = app
        .workbench_tabs
        .iter()
        .find(|(_, tab)| *tab == WorkbenchTab::Diff)
        .unwrap();
    assert_eq!(diff_tab.height, 3);
    let tab_y = diff_tab.y + 1;
    assert_eq!(tab_y, panel.y + 1);
    let buffer = terminal.backend().buffer();
    let row = |y| {
        (panel.x + 2..panel.right() - 2)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    assert!(row(tab_y).starts_with(" 1 Summary  2 PTY  3 Diff  4 Conversation "));
    assert!(row(tab_y).ends_with("+2 / −0"));
    assert!(row(tab_y - 1).trim().is_empty());
    assert!(row(tab_y + 1).trim().is_empty());
}

#[test]
fn workbench_diff_mouse_opens_the_clicked_file_after_the_list_scrolls() {
    for (width, compact) in [(160, false), (80, true)] {
        let mut app = test_app();
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            change_kind: crate::lean::tasks::ChangeKind::Code,
            ..Default::default()
        });
        app.open_diff("worker:t1");
        let files = (0..24)
            .map(|index| {
                serde_json::json!({
                    "path": format!("file-{index:02}.rs"),
                    "status": "modified",
                    "added": 1, "removed": 0, "binary": false,
                    "lines": [{"kind": "add", "old": null, "new": 1, "text": format!("change {index}")}],
                })
            })
            .collect::<Vec<_>>();
        app.diff
            .as_mut()
            .unwrap()
            .load(Ok(serde_json::json!({"files": files})));
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        let pointer = |app: &mut App, terminal: &Terminal<TestBackend>, text, kind| {
            let buffer = terminal.backend().buffer();
            let (column, row) = (0..buffer.area.height)
                .find_map(|y| {
                    let line = (0..width)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>();
                    let x = line.find(text)?;
                    Some((unicode_width::UnicodeWidthStr::width(&line[..x]) as u16, y))
                })
                .unwrap_or_else(|| panic!("missing {text:?} at width {width}"));
            app.mouse(event::MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
        };
        let click = MouseEventKind::Down(MouseButton::Left);
        for _ in 0..20 {
            app.key(key_press(KeyCode::Char(']')));
        }
        terminal.draw(|frame| app.draw(frame)).unwrap();
        if compact {
            pointer(&mut app, &terminal, "[Files]", click);
            terminal.draw(|frame| app.draw(frame)).unwrap();
        }
        assert!(!terminal_text(&terminal).contains("M file-00.rs"));
        pointer(
            &mut app,
            &terminal,
            "M file-20.rs",
            MouseEventKind::ScrollDown,
        );
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(terminal_text(&terminal).contains("M file-21.rs"));
        pointer(&mut app, &terminal, "M file-19.rs", click);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(
            app.diff.as_ref().and_then(DiffView::target).as_deref(),
            Some("diff:t1:file-19.rs:1")
        );
        assert!(terminal_text(&terminal).contains("change 19"));
    }
}

#[test]
fn expanded_card_panels_stay_inside_the_card_when_the_graph_scrolls() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view.tasks = (1..=4)
        .map(|n| view::TaskRow {
            id: format!("t{n}"),
            title: format!("task {n}"),
            depends_on: if n > 1 {
                vec![format!("t{}", n - 1)]
            } else {
                Vec::new()
            },
            ..Default::default()
        })
        .collect();
    app.selected = "worker:t2".into();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let graph_area = app.graph_area.unwrap();
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: graph_area.x + graph_area.width / 2,
        row: graph_area.y + graph_area.height / 2,
        modifiers: KeyModifiers::NONE,
    });
    let panned = app.offset;
    app.key(key_press(KeyCode::Enter));
    app.workbench_select_tab(WorkbenchTab::Summary);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.offset, panned);
    let before = app.workbench_areas;
    assert!(!before.split && before.list_visible);
    app.offset.1 += 6;
    let offset = app.offset;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(
        app.workbench_areas, before,
        "graph panning cannot move Workbench panels"
    );
    for (width, height) in [(100, 24), (99, 23), (80, 30), (120, 40)] {
        terminal.backend_mut().resize(width, height);
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let areas = app.workbench_areas;
        let viewport = Rect::new(0, 0, width, height);
        for area in [
            areas.list,
            areas.header,
            areas.content,
            areas.separator,
            areas.terminal,
            areas.footer,
        ] {
            if !area.is_empty() {
                assert_eq!(area.intersection(viewport), area);
            }
        }
        let details = app.details.as_ref().unwrap();
        assert_eq!(
            details.text_area.intersection(areas.content),
            details.text_area
        );
        for native in details.native_areas {
            if !native.is_empty() {
                assert_eq!(native.intersection(areas.terminal), native);
            }
        }
        if areas.split {
            assert_eq!(areas.content.bottom(), areas.separator.y);
            assert_eq!(areas.separator.bottom(), areas.terminal.y);
        }
        assert_eq!(app.offset, offset);
        assert_eq!(app.selected, "worker:t2");
    }
    app.key(key_press(KeyCode::Char('z')));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.workbench_areas.terminal.is_empty());
    app.key(key_press(KeyCode::Esc));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!app.workbench_areas.split);
    app.key(key_press(KeyCode::Esc));
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert_eq!(app.offset, offset);
    assert_eq!(app.selected, "worker:t2");
}

#[test]
fn expanded_task_frame_keeps_one_cell_margin_across_viewport_resizes() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view.tasks = vec![
        view::TaskRow {
            id: "t1".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "t2".into(),
            depends_on: vec!["t1".into()],
            ..Default::default()
        },
        view::TaskRow {
            id: "t3".into(),
            depends_on: vec!["t1".into()],
            ..Default::default()
        },
    ];
    app.selected = "worker:t3".into();
    app.graph_expanded = Some(app.selected.clone());
    app.graph_revealed = None;
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let mut previous_frame_origin = None;
    for (width, height) in [(120, 40), (80, 24), (12, 5)] {
        if width == 80 {
            app.view.tasks[2].depends_on = vec!["t2".into()];
            app.generation += 1;
            // A resize can leave an offset for the previous expanded geometry.
            app.offset = (0, 0);
        }
        terminal.backend_mut().resize(width, height);
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();

        let viewport = app.graph_area.expect("the full graph view rendered");
        let graph = graph::Graph::new_with_expanded(
            &app.view,
            &app.graph_scope_with_exception(),
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
            app.graph_expanded.clone(),
            app.graph_tab,
        );
        let node = graph.node("worker:t3").expect("expanded worker node");
        let frame = graph
            .frames
            .iter()
            .find(|frame| frame.key == node.group.as_deref().unwrap())
            .unwrap();
        let frame_origin = (frame.x, frame.y);
        if width == 80 {
            assert_ne!(
                frame_origin,
                previous_frame_origin.unwrap(),
                "resized layout must move the selected frame"
            );
        }
        previous_frame_origin = Some(frame_origin);
        let frame_screen = (
            i32::from(viewport.x) + i32::from(frame.x) - i32::from(app.offset.0),
            i32::from(viewport.y) + i32::from(frame.y) - i32::from(app.offset.1),
        );
        let node_screen = (
            i32::from(viewport.x) + i32::from(node.x) - i32::from(app.offset.0),
            i32::from(viewport.y) + i32::from(node.y) - i32::from(app.offset.1),
        );
        let viewport_right = i32::from(viewport.right());
        let viewport_bottom = i32::from(viewport.bottom());

        if width >= 40 && height >= 16 {
            for (label, (x, y), card_width, card_height) in [
                ("frame", frame_screen, frame.width, frame.height),
                ("node", node_screen, node.width, node.height),
            ] {
                assert_eq!(
                    x,
                    i32::from(viewport.x) + 1,
                    "{label} left {width}x{height}"
                );
                assert_eq!(y, i32::from(viewport.y) + 1, "{label} top {width}x{height}");
                assert_eq!(
                    x + i32::from(card_width),
                    viewport_right - 1,
                    "{label} right {width}x{height}"
                );
                assert_eq!(
                    y + i32::from(card_height),
                    viewport_bottom - 1,
                    "{label} bottom {width}x{height}"
                );
            }
            assert_eq!(
                (node.x, node.y, node.width, node.height),
                (frame.x, frame.y, frame.width, frame.height)
            );
        } else {
            let [clipped_card, title, content] =
                graph::expanded_card_areas(viewport, node_screen, (node.width, node.height));
            let frame_bounds =
                graph::expanded_card_areas(viewport, frame_screen, (frame.width, frame.height))[0];
            for rect in [clipped_card, frame_bounds, title, content] {
                if !rect.is_empty() {
                    assert!(rect.x >= viewport.x && rect.y >= viewport.y);
                    assert!(rect.right() <= viewport.right());
                    assert!(rect.bottom() <= viewport.bottom());
                }
            }
        }

        let normal = graph::Graph::new_with_viewport(
            &app.view,
            &app.graph_scope_with_exception(),
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        let normal_node = normal.node("worker:t2").unwrap();
        let expanded_sibling = graph.node("worker:t2").unwrap();
        assert_eq!(
            (expanded_sibling.width, expanded_sibling.height),
            (normal_node.width, normal_node.height),
            "ordinary card dimensions changed at {width}x{height}"
        );
    }
}

#[test]
fn grouped_task_long_title_keeps_incoming_routes_visible_after_resize() {
    let mut app = test_app();
    app.view.tasks = vec![
        view::TaskRow {
            id: "parent".into(),
            ..Default::default()
        },
        view::TaskRow {
            id: "child".into(),
            title: "A long task title 👩‍💻 é whose text reaches the edge".into(),
            depends_on: vec!["parent".into()],
            ..Default::default()
        },
    ];
    app.selected = "worker:child".into();
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    for (width, height) in [(160, 50), (120, 40), (80, 24)] {
        for ascii in [false, true] {
            let theme = Theme::new(true, ascii);
            terminal.backend_mut().resize(width, height);
            terminal.resize(Rect::new(0, 0, width, height)).unwrap();
            terminal
                .draw(|frame| app.draw_with_theme(frame, &theme))
                .unwrap();
            let graph = app.graph_for_key();
            let node = graph.node("worker:child").unwrap();
            let viewport = app.graph_area.unwrap();
            let routes = graph.edge_routes(app.relations);
            let (_, _, route) = routes
                .iter()
                .find(|(_, to, _)| *to == "worker:child")
                .unwrap();
            let &(x, y) = route.last().unwrap();
            assert_eq!(y + 1, node.y);
            let screen_x = viewport.x + x - app.offset.0;
            let screen_y = viewport.y + y - app.offset.1;
            assert!(viewport.contains((screen_x, screen_y).into()));
            assert_eq!(
                terminal.backend().buffer()[(screen_x, screen_y)].symbol(),
                if ascii { "v" } else { "▼" }
            );
        }
    }
}

#[test]
fn expanded_standalone_agent_keeps_one_cell_canvas_margin_across_resizes() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view
        .agents
        .insert(view::ORCHESTRATOR.into(), view::Agent::default());
    app.selected = view::ORCHESTRATOR.into();
    app.graph_expanded = Some(app.selected.clone());
    app.graph_revealed = None;
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();

    for (width, height) in [(120, 40), (80, 24), (12, 5)] {
        terminal.backend_mut().resize(width, height);
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let viewport = app
            .graph_area
            .expect("graph rendered at minimum dimensions");
        let graph = graph::Graph::new_with_expanded(
            &app.view,
            &app.graph_scope_with_exception(),
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
            app.graph_expanded.clone(),
            app.graph_tab,
        );
        let node = graph
            .node(view::ORCHESTRATOR)
            .expect("expanded standalone agent");
        assert!(node.group.is_none());
        let screen = (
            i32::from(viewport.x) + i32::from(node.x) - i32::from(app.offset.0),
            i32::from(viewport.y) + i32::from(node.y) - i32::from(app.offset.1),
        );
        if width >= 40 && height >= 16 {
            assert_eq!(screen.0, i32::from(viewport.x) + 1, "{width}x{height} left");
            assert_eq!(screen.1, i32::from(viewport.y) + 1, "{width}x{height} top");
            assert_eq!(node.width + 2, app.graph_viewport.unwrap().0);
            assert_eq!(node.height + 2, app.graph_viewport.unwrap().1);
        } else {
            let [card, title, content] =
                graph::expanded_card_areas(viewport, screen, (node.width, node.height));
            for rect in [card, title, content] {
                if !rect.is_empty() {
                    assert!(rect.x >= viewport.x && rect.y >= viewport.y);
                    assert!(rect.right() <= viewport.right());
                    assert!(rect.bottom() <= viewport.bottom());
                }
            }
        }
    }
}

#[test]
fn wheel_over_an_expanded_card_scrolls_its_tab_not_the_graph() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view.tasks = (1..=4)
        .map(|n| view::TaskRow {
            id: format!("t{n}"),
            title: format!("task {n}"),
            depends_on: if n > 1 {
                vec![format!("t{}", n - 1)]
            } else {
                Vec::new()
            },
            ..Default::default()
        })
        .collect();
    app.selected = "worker:t2".into();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.key(key_press(KeyCode::Enter));
    app.workbench_select_tab(WorkbenchTab::Summary);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.details.as_mut().unwrap().task = Some(serde_json::json!({"round": 1}));
    app.view.messages = (0..100)
        .map(|n| view::MessageEntry {
            id: format!("message-{n}"),
            sent_at: None,
            text: format!("message {n}"),
            sender: "worker:t2".into(),
            target: "worker:t2".into(),
            state: "sent".into(),
            kind: "message".into(),
        })
        .collect();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
    app.details
        .as_mut()
        .unwrap()
        .prepare_workbench_details(None, WorkbenchTab::Conversation);
    app.details.as_mut().unwrap().follow = false;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = app.workbench_areas.content;
    let offset = app.offset;
    let wheel = |kind| event::MouseEvent {
        kind,
        column: area.x + area.width / 2,
        row: area.y + area.height / 2,
        modifiers: KeyModifiers::NONE,
    };
    let before = terminal_text(&terminal);
    app.mouse(wheel(event::MouseEventKind::ScrollDown));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.mouse(wheel(event::MouseEventKind::ScrollDown));
    assert_eq!(
        app.offset, offset,
        "the wheel moved the graph under the card"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.details.as_ref().unwrap().scroll, 6);
    assert_ne!(terminal_text(&terminal), before);
    app.mouse(wheel(event::MouseEventKind::ScrollUp));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.details.as_ref().unwrap().scroll, 3);
    app.workbench_select_tab(WorkbenchTab::Pty);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let received = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    assert!(app.native_focused());
    let native = app.details.as_ref().unwrap().native_areas[0];
    assert_eq!(native.y, app.workbench_areas.terminal.y);
    let mouse = event::MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: native.x + native.width / 2,
        row: native.y,
        modifiers: KeyModifiers::NONE,
    };
    app.mouse(mouse);
    assert!(
        matches!(received.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Mouse { event }))
        if event.column == mouse.column - native.x && event.row == 0 && event.kind == mouse.kind)
    );
    app.key(key_ctrl(']'));
    app.workbench_select_tab(WorkbenchTab::Conversation);
    assert_eq!(app.details.as_ref().unwrap().scroll, 3);
    assert_eq!(app.offset, offset);
    assert_eq!(app.selected, "worker:t2");
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("worker:t2".into())
    );
}

#[test]
fn graph_comment_popup_shows_scoped_history_and_keeps_the_element_draft() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    app.comment_drafts.insert(
        App::comment_key(&app.conversation, app.view.plan.as_deref(), "worker:t1"),
        "draft comment".into(),
    );
    app.view.comments.insert(
        7,
        view::Comment {
            id: 7,
            plan_id: None,
            target: "worker:t1".into(),
            text: "existing element note".into(),
            status: "open".into(),
        },
    );

    app.key(key_press(KeyCode::Char('c')));
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t1");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "draft comment");

    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(text.contains("existing element note"));
    assert!(text.contains("draft comment"));
}

pub fn test_app() -> App {
    App::test_app()
}

pub(super) fn drawn_app(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal
}

pub(super) fn send_mouse(app: &mut App, kind: event::MouseEventKind, (column, row): (u16, u16)) {
    assert!(app.mouse(event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }));
}

/// Where `label` is first painted inside `area`.
pub(super) fn painted_at(terminal: &Terminal<TestBackend>, area: Rect, label: &str) -> (u16, u16) {
    let buffer = terminal.backend().buffer();
    for row in area.y..area.bottom() {
        for column in area.x..area.right() {
            let text: String = (column..area.right())
                .map(|x| buffer[(x, row)].symbol())
                .collect();
            if text.starts_with(label) {
                return (column, row);
            }
        }
    }
    panic!("{label:?} is not painted");
}

/// Draws the app, then presses and returns where `title` is painted.
fn click_picker_item(app: &mut App, title: &str) -> (u16, u16) {
    let terminal = drawn_app(app, 80, 24);
    let position = painted_at(&terminal, terminal.backend().buffer().area, title);
    send_mouse(
        app,
        event::MouseEventKind::Down(event::MouseButton::Left),
        position,
    );
    position
}

pub fn key_press(code: KeyCode) -> event::KeyEvent {
    event::KeyEvent::new(code, KeyModifiers::NONE)
}

pub fn key_ctrl(ch: char) -> event::KeyEvent {
    event::KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

#[test]
fn global_navigation_shortcuts_route_before_screens_and_keep_editor_ctrl_k() {
    let mut app = test_app();
    app.diff = Some(DiffView::new("t1".into()));
    assert!(app.key_inner(key_press(KeyCode::Char(':'))));
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Commands);
    app.picker = None;
    assert!(app.key_inner(key_press(KeyCode::Char('F'))));
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::History);

    app.picker = None;
    assert!(app.key_inner(key_press(KeyCode::Char('w'))));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.navigation.target, WorkbenchTarget::Session);
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert_eq!(
        app.navigation.presentation().focus,
        NavigationFocus::WorkbenchContent
    );
    assert!(app.details.is_some());
    app.details = None;
    app.navigation.screen = Screen::Graph;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "comment:test".into(),
        input: InputBuffer {
            text: "hello world".into(),
            cursor: 5,
            preferred_col: None,
        },
    });
    assert!(app.key_inner(key_ctrl('k')));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "hello");
    assert_eq!(app.navigation.screen, Screen::Graph);
}

#[test]
fn configuration_types_the_palette_and_help_keys_into_its_fields() {
    let mut app = test_app();
    app.config_editor = Some(
        config::ConfigEditor::new(
            include_str!("../../../examples/antislop.toml"),
            "project.toml".into(),
        )
        .unwrap(),
    );
    for ch in [':', '?'] {
        assert!(app.key_inner(key_press(KeyCode::Char(ch))));
    }
    assert!(app.picker.is_none() && app.help.is_none());
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen = terminal_text(&terminal);
    for key in ["Ctrl+N add", "Ctrl+D delete"] {
        assert!(screen.contains(key), "{key} is missing: {screen}");
    }
    assert!(app.key_inner(key_press(KeyCode::F(2))));
    assert!(app.key_inner(key_press(KeyCode::Char('?'))));
    assert_eq!(app.help, Some(Help::Config));
    assert!(
        Help::Config
            .lines_for_width(80)
            .iter()
            .any(|line| line.contains("Shift+←/→"))
    );
}

#[test]
fn active_picker_owns_global_shortcuts_and_escape_before_zoom() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation
        .update_presentation(|presentation| presentation.split = true);
    app.navigation.zoom(true);
    app.set_focus(Focus::Graph);
    app.picker = Some(Picker::new(Kind::History));
    app.picker.as_mut().unwrap().query = "keep query".into();

    for key in [key_ctrl('p'), key_ctrl('f'), key_ctrl('t'), key_ctrl('k')] {
        assert!(app.key_inner(key));
        assert_eq!(app.picker.as_ref().unwrap().kind, Kind::History);
        assert_eq!(app.picker.as_ref().unwrap().query, "keep query");
        assert!(app.navigation.presentation().zoomed);
        assert_eq!(app.navigation.screen, Screen::Workbench);
    }
    assert!(app.details.is_none());

    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(app.picker.is_none());
    assert!(app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);
}

#[test]
fn interview_owns_global_navigation_shortcuts_except_its_command_palette() {
    let mut app = test_app();
    let question = serde_json::from_value(serde_json::json!({
        "id": "scope",
        "context": "Choose a scope.",
        "question": "Which scope?",
        "options": [{"label": "Small"}, {"label": "Full"}]
    }))
    .unwrap();
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((42, question));
    app.sync_interview();
    app.run_workflow(Command::InterviewQuestion);
    let active = app.active_conversation_key();
    app.interview_forms
        .get_mut(&active)
        .unwrap()
        .paste("preserve this answer");

    assert!(app.key_inner(key_ctrl('t')));
    assert!(app.key_inner(key_ctrl('f')));
    assert!(app.details.is_none());
    assert!(app.picker.is_none());
    assert_eq!(
        app.interview_forms[&active].input.text,
        "preserve this answer"
    );

    app.interview_forms
        .get_mut(&app.active_conversation_key())
        .unwrap()
        .selected = 0;
    assert!(app.key_inner(key_press(KeyCode::Char(':'))));
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Commands);
    assert_eq!(
        app.interview_forms[&active].input.text,
        "preserve this answer"
    );
}

#[test]
fn interview_escape_closes_the_form_before_restoring_zoomed_split() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.update_presentation(|p| p.split = true);
    app.navigation.zoom(true);
    let question = serde_json::from_value(serde_json::json!({
        "id": "scope",
        "context": "Choose a scope.",
        "question": "Which scope?",
        "options": [{"label": "Small"}, {"label": "Full"}]
    }))
    .unwrap();
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((42, question));
    app.sync_interview();
    app.run_workflow(Command::InterviewQuestion);

    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(!app.interview_forms[&app.active_conversation_key()].visible);
    assert!(app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);

    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(!app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);
}

#[test]
fn ctrl_k_deletes_to_end_in_editing_details_composer() {
    let mut app = test_app();
    let mut details = Details::default();
    details.editing = true;
    details.key = "worker:t1".into();
    details.conversation = app.conversation.clone();
    details.input_width = [40, 40];
    let composer_key = details.composer_key();
    details.drafts.borrow_mut().insert(
        composer_key,
        Composer {
            input: InputBuffer {
                text: "keep delete this".into(),
                cursor: "keep ".len(),
                preferred_col: None,
            },
            ..Composer::default()
        },
    );
    app.details = Some(details);

    assert!(app.key_inner(key_ctrl('k')));

    let details = app.details.as_ref().unwrap();
    let composer = details.drafts.borrow();
    let input = &composer[&details.composer_key()].input;
    assert_eq!(input.text, "keep ");
    assert_eq!(input.cursor, "keep ".len());
    assert!(details.editing);
}

#[test]
fn escape_restores_zoom_split_before_leaving_workbench() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.update_presentation(|p| p.split = true);
    app.navigation.zoom(true);
    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(!app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert_eq!(app.navigation.screen, Screen::Graph);
}

#[test]
fn escape_restores_zoom_split_while_workbench_terminal_has_focus() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    }];
    app.key(key_press(KeyCode::Enter));
    app.workbench_select_tab(WorkbenchTab::Pty);
    app.key(key_press(KeyCode::Tab));
    app.key(key_press(KeyCode::Char('z')));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
    assert!(!app.native_focused(), "terminal starts in preview");
    app.key(key_press(KeyCode::Esc));
    assert!(!app.navigation.presentation().zoomed);
    assert!(!app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);

    app.key(key_press(KeyCode::Char('z')));
    let received = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    assert!(app.native_focused());
    let escape = key_press(KeyCode::Esc);
    app.key(escape);
    assert!(
        matches!(received.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Key { event })) if event == escape)
    );
    assert!(app.navigation.presentation().zoomed);
    app.key(key_ctrl(']'));
    assert!(!app.native_focused());
    assert!(received.try_recv().is_err());
    app.key(escape);
    assert!(!app.navigation.presentation().zoomed);
    assert_eq!(app.navigation.screen, Screen::Workbench);
    app.key(escape);
    app.key(escape);
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert_eq!(app.selected, "worker:t1");
}

#[test]
fn reopening_a_workbench_target_does_not_restore_a_closed_composer_focus() {
    let mut app = test_app();
    app.view.tasks.push(view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    });
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().task_uuid = Some("task-uuid".into());
    app.key(key_press(KeyCode::Char('i')));
    assert!(app.details.as_ref().unwrap().editing);
    app.open_details("reviewer:t1".into());
    app.open_details("worker:t1".into());
    assert!(!app.details.as_ref().unwrap().editing);
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    app.key(key_press(KeyCode::Tab));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
}

#[test]
fn rendered_workbench_tabs_are_clickable_and_leave_native_input() {
    let theme = Theme::new(true, false);
    for (target, brief) in [
        ("conversation", "Prepare a workspace export"),
        (ORCHESTRATOR, "Coordinate the session"),
        (
            crate::lean::COMMENT_ORCHESTRATOR,
            "Address the submitted comments",
        ),
        (crate::lean::PLANNER, "Turn the agreed scope into a plan"),
        (view::PLAN_REVIEWER, "Review the proposed plan"),
        (view::AUDITOR, "Verify the completed work"),
        ("worker:t1", "Write the export"),
        ("reviewer:t1", "checks settled"),
    ] {
        let mut app = test_app();
        app.view.requirements_summary = "Prepare a workspace export".into();
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            goal: "Write the export".into(),
            change_kind: crate::lean::tasks::ChangeKind::Code,
            ..Default::default()
        });
        if target != "conversation" {
            app.view.agents.insert(
                target.into(),
                view::Agent {
                    provider: "codex".into(),
                    busy_ms: 60_000,
                    ..Default::default()
                },
            );
        }
        app.open_details(target.into());
        if target == "reviewer:t1" {
            app.details.as_mut().unwrap().load_task(serde_json::json!({
                "spec": {"goal":"Write the export"},
                "checks": [{"id":"goal","state":"settled","status":"ok"}]
            }));
        }
        app.workbench_select_tab(WorkbenchTab::Summary);
        let _native = app.bind_native_input_for_test();
        let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(terminal_text(&terminal).contains(brief), "{target}");
        let expected_tabs = app.workbench_tabs.clone();
        for tab in workbench::tabs_for(target, target.contains(':')) {
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let (hit, _) = app
                .workbench_tabs
                .iter()
                .find(|(_, value)| *value == tab)
                .unwrap();
            let hit = *hit;
            app.navigation
                .update_presentation(|state| state.native_input = true);
            app.mouse(event::MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hit.x,
                row: hit.y,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(app.navigation.presentation().tab, tab, "{target}");
            assert!(!app.navigation.presentation().native_input, "{target}");
            assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
            terminal
                .draw(|frame| app.draw_with_theme(frame, &theme))
                .unwrap();
            assert_eq!(app.workbench_tabs, expected_tabs, "{target} {tab:?}");
            let area = app.workbench_areas.content;
            let buffer = terminal.backend().buffer();
            assert_eq!(hit.height, 3, "{target} {tab:?}");
            let label_y = hit.y + 1;
            assert_eq!(buffer[(hit.x, label_y)].symbol(), " ");
            assert_eq!(buffer[(hit.right() - 1, label_y)].symbol(), " ");
            for y in hit.y..hit.bottom() {
                for x in area.x..area.right() {
                    let expected = if hit.contains((x, y).into()) {
                        theme.card()
                    } else {
                        theme.workbench_tab_bar()
                    };
                    assert_eq!(
                        Some(buffer[(x, y)].bg),
                        expected.bg,
                        "{target} {tab:?} at ({x}, {y})"
                    );
                }
            }
            let row = |y| {
                (area.x..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            if target != "conversation" {
                assert!(row(label_y).contains("codex"), "{target} {tab:?}");
                assert!(row(label_y).contains("busy 1 min"), "{target} {tab:?}");
            }
            assert!(row(label_y - 1).trim().is_empty(), "{target} {tab:?}");
            assert!(row(label_y + 1).trim().is_empty(), "{target} {tab:?}");
        }
        terminal.draw(|frame| app.draw(frame)).unwrap();
        app.key(key_press(KeyCode::Char('t')));
        assert!(app.native_focused());
        let content = app.workbench_areas.content;
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: content.x + content.width / 2,
            row: content.y + content.height / 2,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.native_focused());
        app.workbench_select_tab(WorkbenchTab::Pty);
        app.key(key_press(KeyCode::Tab));
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
        app.key(key_press(KeyCode::Tab));
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
    }
}

#[test]
fn compact_workbench_tab_navigation_reveals_and_focuses_content() {
    let mut app = test_app();
    app.open_details("conversation".into());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    app.workbench_select_tab(WorkbenchTab::Pty);
    app.key(key_press(KeyCode::Tab));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(app.workbench_areas.content.height, 3);
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
    app.key(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(
        app.navigation.presentation().tab,
        WorkbenchTab::Conversation
    );
    assert!(!app.workbench_areas.content.is_empty());
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(
        !app.workbench_tabs.is_empty(),
        "session history retains its tab strip"
    );
}

#[test]
fn phone_controls_open_inspector_and_full_width_session_tasks() {
    for width in [40, 68, 80] {
        let mut app = test_app();
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            title: "Phone task".into(),
            ..Default::default()
        });
        let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let hit = app
            .chrome_keys
            .iter()
            .find(|(_, code, modifiers)| *code == KeyCode::Char('b') && modifiers.is_empty())
            .unwrap()
            .0;
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(terminal_text(&terminal).contains("PTY"), "width {width}");
        app.open_details("conversation".into());
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let hit = app
            .chrome_keys
            .iter()
            .find(|(_, code, modifiers)| *code == KeyCode::Char('b') && modifiers.is_empty())
            .unwrap()
            .0;
        assert_eq!(hit.y + 1, app.workbench_areas.footer.bottom());
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.workbench_areas.list_visible);
        assert!(app.workbench_areas.content.is_empty());
        assert!(terminal_text(&terminal).contains("Phone task"));
        app.key(key_press(KeyCode::Down));
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.workbench_areas.list_visible);
        app.key(key_press(KeyCode::Enter));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!app.workbench_areas.list_visible);
        assert!(!app.workbench_areas.content.is_empty());
    }
}

#[test]
fn proposed_plan_opens_for_review_and_keeps_a_persistent_entry_after_dismissal() {
    for editing in [false, true] {
        let mut app = test_app();
        app.input = InputBuffer::with_text("Unsent draft 👩‍💻");
        if editing {
            app.key(key_press(KeyCode::Char('i')));
        }
        app.apply_update(Update::Events {
            conversation: app.active_conversation_key(), generation: app.generation,
            events: vec![serde_json::json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","revision_token":"r1","document":"# Reviewable plan","tasks":[{"id":"t1","title":"Phone task","change_kind":"none"}]}})],
            idle: true, observer: false,
        });
        assert_eq!(app.plan_view.is_some(), !editing);
        if !editing {
            app.key(key_press(KeyCode::Esc));
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(terminal_text(&terminal).contains("Review plan"));
        let hit = app
            .direction_choices
            .iter()
            .find(|(_, action)| matches!(action, render::direction::Action::Plan))
            .unwrap()
            .0;
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.plan_view.is_some());
        assert!(terminal_text(&terminal).contains("a accept"));
        assert_eq!(app.input.text, "Unsent draft 👩‍💻");
    }
}

#[test]
fn workbench_navigation_keeps_role_tab_round_focus_and_split_preferences_per_target() {
    let mut app = test_app();
    app.terminal_area = Rect::new(0, 0, 160, 50);
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        round: 2,
        reviewer_summary: Some("Review".into()),
        ..Default::default()
    }];
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.navigation.focus = NavigationFocus::WorkbenchContent;
    app.details = Some(Details::new("worker:t1".into()));
    app.details.as_mut().unwrap().available_rounds = vec![1, 2];
    app.details.as_mut().unwrap().selected_round = Some(1);

    assert!(app.key_inner(key_press(KeyCode::Tab)));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(app.key_inner(key_press(KeyCode::BackTab)));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(app.key_inner(key_press(KeyCode::Tab)));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(app.key_inner(key_press(KeyCode::Char('b'))));
    assert!(!app.navigation.presentation().list_visible);
    app.navigation
        .update_presentation(|presentation| presentation.split = false);
    assert!(app.key_inner(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    assert!(app.key_inner(event::KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT)));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert!(app.key_inner(event::KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)));
    assert!(app.key_inner(key_press(KeyCode::Char('.'))));
    assert_eq!(app.navigation.presentation().round, None);

    assert!(app.key_inner(key_press(KeyCode::Char('W'))));
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("reviewer:t1".into())
    );
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(app.key_inner(key_press(KeyCode::Char('W'))));
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("worker:t1".into())
    );
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert!(!app.navigation.presentation().list_visible);
    assert!(!app.navigation.presentation().split);
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    assert_eq!(app.navigation.presentation().round, None);
}

#[test]
fn workbench_alt_resize_and_mouse_drag_share_the_saved_split_ratio() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Session;
    app.terminal_area = Rect::new(0, 0, 120, 40);
    app.navigation.update_presentation(|p| p.split = true);
    app.workbench_areas = workbench::areas(
        app.terminal_area,
        &app.navigation.presentation(),
        NavigationFocus::WorkbenchContent,
    );
    let alt_down = event::KeyEvent::new(KeyCode::Down, KeyModifiers::ALT);
    assert!(app.key_inner(alt_down));
    assert_eq!(app.navigation.presentation().terminal_percent, 55);

    let separator = app.workbench_areas.separator;
    assert!(app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: separator.x,
        row: separator.y,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(app.mouse(event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: separator.x,
        row: separator.y.saturating_sub(5),
        modifiers: KeyModifiers::NONE,
    }));
    assert!(app.navigation.presentation().terminal_percent > 55);

    let remembered = app.navigation.presentation().terminal_percent;
    app.terminal_area = Rect::new(0, 0, 80, 23);
    app.workbench_areas = workbench::areas(
        app.terminal_area,
        &app.navigation.presentation(),
        NavigationFocus::WorkbenchContent,
    );
    assert!(!app.workbench_areas.split);
    assert!(app.key_inner(alt_down));
    assert_eq!(app.navigation.presentation().terminal_percent, remembered);
}

#[test]
fn escape_closes_details_editor_before_restoring_zoomed_split() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.update_presentation(|p| p.split = true);
    app.navigation.zoom(true);
    let mut details = Details::default();
    details.editing = true;
    app.details = Some(details);

    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(!app.details.as_ref().unwrap().editing);
    assert!(app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);

    assert!(app.key_inner(key_press(KeyCode::Esc)));
    assert!(!app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
    assert_eq!(app.navigation.screen, Screen::Workbench);
}

#[test]
fn escape_closes_comment_editor_before_restoring_zoomed_split() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.update_presentation(|p| p.split = true);
    app.navigation.zoom(true);
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("unsent comment"),
    });

    assert!(app.key_inner(key_press(KeyCode::Esc)));

    assert!(app.editor.is_none());
    assert_eq!(app.get_comment_draft("worker:t1").text, "unsent comment");
    assert!(app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
}

#[test]
fn escape_closes_plan_view_before_restoring_zoomed_split() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.update_presentation(|p| p.split = true);
    app.navigation.zoom(true);
    app.plan_view = Some(PlanView::new("p1".into()));

    assert!(app.key_inner(key_press(KeyCode::Esc)));

    assert!(app.plan_view.is_none());
    assert!(app.navigation.presentation().zoomed);
    assert!(app.navigation.presentation().split);
}

/// A dialog the user has not answered is queue state, not a surface that has
/// to be opened: it is at the head whether or not anyone looks, and the keys
/// the dock names answer it.
#[test]
fn a_decision_nobody_answered_stays_queued_and_enter_answers_it() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.approvals.push(view::PendingApproval {
        request: "r1".into(),
        seq: 5,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "Allow the requested action?".into(),
        orchestrator: false,
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
    });
    let dialog = decision_queue::QueueId::Approval("r1".into());
    assert_eq!(
        app.decision_queue().first().map(|head| head.id.clone()),
        Some(dialog.clone())
    );
    // Putting a dialog out of sight used to need a surface to bring it back.
    // There is none: F2 opens nothing, and the decision never left the queue.
    app.key(key_press(KeyCode::F(2)));
    assert!(app.picker.is_none() && app.help.is_none());
    assert_eq!(
        app.decision_queue().len(),
        1,
        "a key the queue does not own took the decision out of it"
    );
    // And the two keys the dock names still carry it back to the daemon.
    assert!(
        app.key(key_press(KeyCode::Enter)),
        "the head refused its own confirm"
    );
    match app.submission(&dialog) {
        decision_queue::Submit::Sending { answer: choice, .. } => assert_eq!(choice, "allow"),
        other => panic!("the head's confirm posted nothing: {other:?}"),
    }
}

#[test]
fn rigor_key_opens_the_workflow_rigor_picker_from_chat_and_graph() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("draft stays here");
    assert!(app.key(key_press(KeyCode::Char('M'))));
    assert!(matches!(
        app.picker.as_ref().map(|picker| picker.kind),
        Some(Kind::Rigor)
    ));
    assert_eq!(app.input.text, "draft stays here");

    app.picker = None;
    app.set_focus(Focus::Graph);
    assert!(app.key(key_press(KeyCode::Char('M'))));
    assert!(matches!(
        app.picker.as_ref().map(|picker| picker.kind),
        Some(Kind::Rigor)
    ));
    assert!(app.graph_expanded.is_none());
}

#[test]
fn ctrl_enter_sends_chat_and_m_opens_the_workflow_rigor_picker() {
    // Enter and Ctrl+Enter both belong to chat or a waiting decision, so neither
    // may open the rigor picker; `M` does.
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    let enter = event::KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL);

    assert!(app.key(enter));
    assert!(app.picker.is_none(), "Ctrl+Enter still opened a picker");

    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("send this, do not open a picker");
    assert!(app.key(enter));
    assert!(app.picker.is_none(), "Ctrl+Enter still opened a picker");
    assert_eq!(
        app.pending_send.as_deref(),
        Some("send this, do not open a picker")
    );
    assert!(app.graph_expanded.is_none());

    app.navigation.focus = NavigationFocus::Navigation;
    assert!(app.key(key_press(KeyCode::Char('M'))));
    assert!(matches!(
        app.picker.as_ref().map(|picker| picker.kind),
        Some(Kind::Rigor)
    ));
}

#[test]
fn help_and_picker_keep_ownership_when_routing_keys() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("chat draft 👩‍💻");
    app.picker = Some(Picker::new(Kind::History));
    app.show_help(Help::Chat);

    assert!(app.key(key_press(KeyCode::Char('x'))));
    assert_eq!(app.picker.as_ref().unwrap().query, "");
    assert_eq!(app.input.text, "chat draft 👩‍💻");

    assert!(app.key(key_press(KeyCode::Esc)));
    assert!(app.help.is_none());
    assert!(app.picker.is_some());
    assert!(app.key(key_press(KeyCode::Char('x'))));
    assert_eq!(app.picker.as_ref().unwrap().query, "x");
    assert_eq!(app.input.text, "chat draft 👩‍💻");
}

#[test]
fn conversation_delete_requires_confirmation_and_explains_current_session_lock() {
    let mut app = test_app();
    app.conversation = "current-session".into();
    let mut picker = Picker::new(Kind::Conversations);
    picker
        .conversations
        .push(crate::lean::tui::palette::ConversationItem {
            id: "current-session".into(),
            project: app.project.clone(),
            title: "Current work".into(),
        });
    app.picker = Some(picker);
    assert!(app.key(key_press(KeyCode::Delete)));
    assert!(app.picker.as_ref().unwrap().confirm_delete);
    let item = click_picker_item(&mut app, "delete Current work");
    let item = (item.0, item.1 + 2);
    send_mouse(
        &mut app,
        event::MouseEventKind::Down(event::MouseButton::Left),
        item,
    );
    send_mouse(&mut app, event::MouseEventKind::ScrollDown, item);
    let picker = app.picker.as_ref().expect("click swallowed");
    assert!(picker.confirm_delete);
    assert_eq!(picker.selected, 0);
    assert!(app.conversation_deletions.is_empty());
    assert!(app.notice.is_none());
    assert!(app.key(key_press(KeyCode::Char('y'))));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
    assert!(app.notice.as_deref().unwrap().contains("Stop this session"));
}

#[test]
fn delete_confirmation_keeps_the_session_identity_it_was_opened_for() {
    let mut app = test_app();
    let mut picker = Picker::new(Kind::Conversations);
    picker.conversations.extend([
        crate::lean::tui::palette::ConversationItem {
            id: "locked-session".into(),
            project: app.project.clone(),
            title: "Locked session".into(),
        },
        crate::lean::tui::palette::ConversationItem {
            id: "other-session".into(),
            project: app.project.clone(),
            title: "Other session".into(),
        },
    ]);
    app.conversation = "locked-session".into();
    app.picker = Some(picker);

    app.key(key_press(KeyCode::Delete));
    let title = click_picker_item(&mut app, "delete Locked session");
    let item = (title.0, title.1 + 2);
    for row in [item.1, item.1 + 1] {
        send_mouse(
            &mut app,
            event::MouseEventKind::Down(event::MouseButton::Left),
            (item.0, row),
        );
        send_mouse(&mut app, event::MouseEventKind::ScrollDown, (item.0, row));
    }
    assert_eq!(app.picker.as_ref().unwrap().selected, 0);
    assert_eq!(app.conversation, "locked-session");
    app.picker.as_mut().unwrap().selected = 1;
    app.key(key_press(KeyCode::Char('y')));

    assert!(app.notice.as_deref().unwrap().contains("Stop this session"));
    assert!(!app.picker.as_ref().unwrap().confirm_delete);
}

#[test]
fn delayed_session_creation_is_scoped_to_its_project_and_latest_request() {
    let mut app = test_app();
    let project = std::path::PathBuf::from("/tmp/antislop-project-a");
    let conn = crate::lean::tui::workspace::ProjectConn::new(project.clone(), app.client.clone());
    app.projects.push(conn);
    app.active_project = 0;
    app.new_conversation_request_id = 2;

    app.apply_update(Update::ConversationCreated {
        project: project.clone(),
        state_dir: app.client.state_dir().to_path_buf(),
        request_id: 1,
        generation: app.generation,
        result: Ok("stale-created-session".into()),
    });

    assert_eq!(app.conversation, "test-conv");
    assert_eq!(
        app.projects[0].conversations[0]["id"],
        "stale-created-session"
    );
}

#[test]
fn delayed_session_creation_does_not_switch_linked_project_context() {
    let mut app = test_app();
    let path_a = std::path::PathBuf::from("/tmp/linked-worktree-a");
    let path_b = std::path::PathBuf::from("/tmp/linked-worktree-b");
    app.projects = vec![
        crate::lean::tui::workspace::ProjectConn::new(path_a.clone(), app.client.clone()),
        crate::lean::tui::workspace::ProjectConn::new(path_b.clone(), app.client.clone()),
    ];
    app.active_project = 0;
    app.new_conversation_request_id = 1;
    let start_generation = app.generation;
    let state_dir = app.client.state_dir().to_path_buf();

    app.switch_project(1, Some("project-b-session".into()));
    app.apply_update(Update::ConversationCreated {
        project: path_a.clone(),
        state_dir,
        request_id: 1,
        generation: start_generation,
        result: Ok("late-project-a-session".into()),
    });

    assert_eq!(app.active_project, 1);
    assert_eq!(app.conversation, "project-b-session");
    assert_eq!(
        app.projects[0].conversations[0]["id"],
        "late-project-a-session"
    );
    assert_eq!(
        app.conversation_projects.get(&ConversationKey::new(
            app.projects[0].client.state_dir(),
            "late-project-a-session"
        )),
        Some(&path_a)
    );
}

#[test]
fn conversation_picker_routes_to_the_selected_projects_client() {
    for by_mouse in [false, true] {
        let mut app = test_app();
        let path_a = std::path::PathBuf::from("/tmp/project-a");
        let path_b = std::path::PathBuf::from("/tmp/project-b");
        app.projects = vec![
            crate::lean::tui::workspace::ProjectConn::new(path_a.clone(), app.client.clone()),
            crate::lean::tui::workspace::ProjectConn::new(path_b.clone(), app.client.clone()),
        ];
        let mut picker = Picker::new(Kind::Conversations);
        picker
            .conversations
            .push(crate::lean::tui::palette::ConversationItem {
                id: "session-b".into(),
                project: path_b.to_string_lossy().into_owned(),
                title: "Project B session".into(),
            });
        app.picker = Some(picker);

        if by_mouse {
            click_picker_item(&mut app, "Project B session");
        } else {
            app.key(key_press(KeyCode::Enter));
        }

        assert_eq!(app.active_project, 1);
        assert_eq!(app.conversation, "session-b");
        assert_eq!(
            app.conversation_projects
                .get(&app.conversation_key("session-b")),
            Some(&path_b)
        );
    }
}

#[test]
fn created_session_hands_the_goal_to_the_existing_composer() {
    let mut app = test_app();
    let project = std::path::PathBuf::from("/tmp/project-b");
    app.projects
        .push(crate::lean::tui::workspace::ProjectConn::new(
            project.clone(),
            app.client.clone(),
        ));
    app.active_project = 0;
    app.new_conversation_request_id = 1;
    app.apply_update(Update::ConversationCreated {
        project,
        state_dir: app.client.state_dir().to_path_buf(),
        request_id: 1,
        generation: app.generation,
        result: Ok("goal-session".into()),
    });

    assert_eq!(app.conversation, "goal-session");
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    app.input = InputBuffer::with_text("Implement the requested feature");
    app.submit();

    assert!(app.sending);
    assert_eq!(
        app.pending_send.as_deref(),
        Some("Implement the requested feature")
    );
    assert_eq!(app.conversation, "goal-session");
}

#[test]
fn project_and_session_shortcuts_and_palette_entries_are_available() {
    let mut app = test_app();
    app.key(key_press(KeyCode::Char('O')));
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Projects);
    app.key(key_press(KeyCode::Esc));
    app.key(key_press(KeyCode::Char('o')));
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Conversations);

    let picker = Picker::new(Kind::Commands);
    let items = picker.items(&app.view);
    assert!(
        items
            .iter()
            .any(|(label, _)| label.to_lowercase().contains("projects"))
    );
    assert!(items.iter().any(|(label, _)| label.contains("sessions")));
    assert!(items.iter().any(|(label, _)| label.contains("New session")));
}

#[test]
fn native_escape_accepts_legacy_and_enhanced_ctrl_bracket() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("Unsent draft 👩‍💻");
    app.open_details("worker:t1".into());
    app.key(key_press(KeyCode::Tab));
    let received = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    assert!(app.native_focused());
    let ctrl_five = key_ctrl('5');
    app.key(ctrl_five);
    assert!(
        matches!(received.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Key { event })) if event == ctrl_five)
    );
    assert!(app.native_focused());
    app.key(key_ctrl(']'));
    assert!(!app.native_focused());
    assert!(received.try_recv().is_err());
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("worker:t1".into())
    );
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.input.text, "Unsent draft 👩‍💻");
}

#[test]
fn ac_key_01_unconditional_pageup_transcript_scroll() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("multiline\ndraft\nmessage");
    app.input.cursor = 5;
    app.key(key_press(KeyCode::PageUp));
    assert_eq!(app.scroll, 10);
    assert_eq!(app.input.cursor, 5);
    app.key(key_press(KeyCode::PageDown));
    assert_eq!(app.scroll, 0);
    assert_eq!(app.input.cursor, 5);
}

#[test]
fn ac_key_02_empty_input_history_scroll() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    assert!(app.input.is_empty());
    app.key(key_press(KeyCode::Up));
    assert_eq!(app.scroll, 1);
    app.key(key_press(KeyCode::Down));
    assert_eq!(app.scroll, 0);
}

#[test]
fn chat_history_escape_restores_grapheme_safe_draft_cursor() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let draft = "e\u{301}👩‍💻 draft";
    let cursor = "e\u{301}👩‍💻".len();
    app.input = InputBuffer::with_text(draft);
    app.input.cursor = cursor;
    app.history = vec!["previous message".into()];

    app.key(key_press(KeyCode::Up));
    assert_eq!(app.input.text, "previous message");
    app.key(key_press(KeyCode::Esc));

    assert_eq!(app.input.text, draft);
    assert_eq!(app.input.cursor, cursor);
    app.input.backspace();
    assert_eq!(app.input.text, "e\u{301} draft");
}

#[test]
fn ac_key_03_multiline_boundary_up() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("line1\nline2");
    app.input.cursor = 2; // on line 0 ('n')
    app.key(key_press(KeyCode::Up));
    // Stays on line 0, does not jump or scroll transcript
    assert_eq!(app.scroll, 0);
    assert_eq!(app.input.cursor, 2);
}

#[test]
fn ac_modal_02_comment_editor_dismissal_preserves_graph_selection() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.selected = "reviewer:t1".into();
    app.editor = Some(Editor {
        diff_anchor: None,
        target: app.selected.clone(),
        input: InputBuffer::with_text("draft comment"),
    });
    assert!(app.key(key_press(KeyCode::Esc)));
    assert!(app.editor.is_none());
    assert_eq!(app.selected, "reviewer:t1");
}

#[test]
fn ac_modal_03_detach_protection_on_non_empty_chat() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("test");
    app.key(key_ctrl('k'));
    let open = app.key(key_press(KeyCode::Esc));
    assert!(open);
    assert_eq!(app.input.text, "test");
}

#[test]
fn ac_modal_04_esc_stays_open_and_explicit_quit_detaches() {
    let mut app = test_app();
    assert!(app.input.is_empty());
    assert!(app.key(key_press(KeyCode::Esc)));
    assert!(!app.key(key_press(KeyCode::Char('q'))));
    assert!(!app.key(event::KeyEvent::new(
        KeyCode::Char('c'),
        KeyModifiers::CONTROL
    )));
}

#[test]
fn ac_modal_05_modal_isolated_plan_shortcuts() {
    let mut app = test_app();
    app.view.apply(&serde_json::json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "A"}]}
    }));
    assert!(app.view.plan_proposed());
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "orchestrator".into(),
        input: InputBuffer::with_text("draft comment"),
    });
    app.editor.as_mut().unwrap().input.cursor = 7;
    app.key(key_ctrl('a'));
    // Moves cursor to line start in editor, does NOT trigger /accept
    assert_eq!(app.editor.as_ref().unwrap().input.cursor, 0);
}

#[test]
fn draft_preservation_across_panel_switching_and_modals() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("@t2 please investigate");
    app.key(key_press(KeyCode::Tab));
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    assert_eq!(app.input.text, "@t2 please investigate");

    app.key(key_press(KeyCode::Char('c')));
    assert!(app.editor.is_some());
    assert_eq!(app.input.text, "@t2 please investigate");

    app.key(key_press(KeyCode::Esc));
    assert!(app.editor.is_none());
    assert_eq!(app.input.text, "@t2 please investigate");

    app.key(key_press(KeyCode::Char('i')));
    assert_eq!(app.navigation.background_focus, Focus::Chat);
    assert_eq!(app.input.text, "@t2 please investigate");
}

#[test]
fn comment_targets_from_graph_and_details() {
    let mut app = test_app();
    app.selected = "worker:t2".into();
    app.set_focus(Focus::Graph);
    app.key(key_press(KeyCode::Char('c')));
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t2");

    app.editor = None;
    app.details = Some(Details::new("reviewer:t1".into()));
    app.key(key_press(KeyCode::Char('c')));
    assert_eq!(app.editor.as_ref().unwrap().target, "reviewer:t1");
}

#[test]
fn execution_decision_opens_the_question_form_without_discarding_chat() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("Unsent chat draft 👩‍💻");
    app.view.workflow_phase = Some("implementation".into());
    app.view.user_decision = true;
    let question = serde_json::from_value(serde_json::json!({"id":"metadata","context":"Scope decision","question":"Allow metadata?","options":[{"label":"Allow"},{"label":"Reject"}]})).unwrap();
    app.view.interview_question = Some((42, question));
    app.sync_interview();
    assert!(app.interview_visible());
    assert_eq!(app.input.text, "Unsent chat draft 👩‍💻");
    app.key(key_press(KeyCode::Esc));
    assert!(!app.interview_visible());
    app.run_workflow(Command::InterviewQuestion);
    assert!(app.interview_visible());
    assert_eq!(app.input.text, "Unsent chat draft 👩‍💻");
    app.view.user_decision = false;
    assert!(!app.interview_visible());
}

#[test]
fn interview_draft_survives_background_failure_and_conversation_switches() {
    let mut app = test_app();
    app.conversation = "interview-a".into();
    app.input = InputBuffer::with_text("Unsent chat draft");
    let question = serde_json::from_value(serde_json::json!({"id":"scope","context":"Scope affects timing.","question":"Which scope?","options":[{"label":"Small"},{"label":"Full"}]})).unwrap();
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((42, question));
    app.sync_interview();
    let key_a = app.conversation_key("interview-a");
    app.interview_forms
        .get_mut(&key_a)
        .unwrap()
        .paste("My own answer 👩‍💻");
    app.help = Some(Help::Chat);
    app.key(event::KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
    app.paste("must stay out of every draft");
    assert_eq!(app.interview_forms[&key_a].input.text, "My own answer 👩‍💻");
    app.help = None;
    app.interview_forms.get_mut(&key_a).unwrap().sending = true;
    app.open("interview-b".into());
    app.stop_poller.store(true, Ordering::SeqCst);
    app.apply_update(Update::InterviewResult {
        conversation: key_a.clone(),
        question: 42,
        result: Err("socket closed".into()),
    });
    assert_eq!(
        app.interview_forms[&key_a].error.as_deref(),
        Some("socket closed")
    );
    assert!(!app.interview_forms[&key_a].sending);
    app.open("interview-a".into());
    app.stop_poller.store(true, Ordering::SeqCst);
    assert_eq!(app.input.text, "Unsent chat draft");
    assert_eq!(app.interview_forms[&key_a].input.text, "My own answer 👩‍💻");
    app.apply_update(Update::InterviewResult {
        conversation: key_a.clone(),
        question: 41,
        result: Ok(()),
    });
    assert!(!app.interview_forms[&key_a].sent);
}

#[test]
fn interview_home_preserves_unsent_answers_without_requesting_approval() {
    let mut app = test_app();
    app.key(key_press(KeyCode::Char('i')));
    app.view.workflow_phase = Some("interview".into());
    app.view.requirements_summary = "Goal and criteria".into();
    app.input = InputBuffer::with_text("Correction 👩‍💻");
    app.key(key_ctrl('a'));
    assert_eq!(app.input.text, "Correction 👩‍💻");
    assert_eq!(app.input.cursor, 0);
    assert!(app.notice.is_none());
    assert!(!app.sending);
}

#[test]
fn chat_ctrl_a_plan_accept_vs_readline_home() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&serde_json::json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "A"}]}
    }));

    // Non-empty draft: Ctrl+A acts as Home
    app.input = InputBuffer::with_text("draft message");
    app.input.cursor = 5;
    app.key(key_ctrl('a'));
    assert_eq!(app.input.cursor, 0);
    assert_eq!(app.input.text, "draft message");
}

#[test]
fn paste_routing_respects_help_modal_and_active_overlays() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("draft");

    // When Help is open, paste does NOT touch chat draft
    app.help = Some(Help::Chat);
    app.paste("pasted while help open");
    assert_eq!(app.input.text, "draft");

    app.help = None;

    // When comment editor is open, paste routes to comment editor, not chat
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "t1".into(),
        input: InputBuffer::with_text("ab"),
    });
    app.editor.as_mut().unwrap().input.cursor = 1;
    app.paste("XYZ");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "aXYZb");
    assert_eq!(app.input.text, "draft");

    app.editor = None;

    // When chat is focused and unobstructed, paste routes to chat at cursor
    app.input.cursor = 0;
    app.paste("new ");
    assert_eq!(app.input.text, "new draft");
}

#[test]
fn comment_drafts_restore_grapheme_cursor_per_conversation() {
    let mut app = test_app();
    app.conversation = "conversation-one".into();
    let mut input = InputBuffer::with_text("e\u{301}👩‍💻");
    input.cursor = 1;
    input.preferred_col = Some(4);
    app.view.plan = Some("original-plan".into());
    let anchor = DiffCommentAnchor {
        plan: "original-plan".into(),
        round: 3,
        revision: "original-diff".into(),
    };
    let target = "diff:t1:example.txt:1";
    app.save_comment_editor(Editor {
        target: target.into(),
        input,
        diff_anchor: Some(anchor.clone()),
    });

    app.conversation = "conversation-two".into();
    assert!(app.get_comment_draft(target).is_empty());
    app.conversation = "conversation-one".into();
    let (restored, restored_anchor) = app.restore_comment_draft(target);
    assert_eq!(restored_anchor, Some(anchor));
    assert_eq!(restored.text, "e\u{301}👩‍💻");
    assert_eq!(restored.cursor, "e\u{301}".len());
    assert_eq!(restored.preferred_col, Some(4));
}

#[test]
fn failed_background_comment_keeps_its_grapheme_cursor() {
    let mut app = test_app();
    app.open("conversation-a".into());
    app.sending_comment = true;
    app.comment_request_id = 17;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("active draft"),
    });
    app.open("conversation-b".into());

    let mut failed_input = InputBuffer::with_text("👩‍💻 note");
    failed_input.cursor = "👩‍💻".len();
    failed_input.preferred_col = Some(4);
    app.apply_update(Update::CommentResult {
        conversation: app.conversation_key("conversation-a"),
        plan: None,
        operation_id: crate::id(),
        generation: 1,
        request_id: 17,
        editor: Editor {
            diff_anchor: None,
            target: "worker:t3".into(),
            input: failed_input,
        },
        result: Err("connection interrupted".into()),
    });

    app.open("conversation-a".into());
    let draft = app.get_comment_draft("worker:t3");
    assert_eq!(draft.text, "👩‍💻 note");
    assert_eq!(draft.cursor, "👩‍💻".len());
    assert_eq!(draft.preferred_col, Some(4));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "active draft");
}

#[test]
fn render_coordination_guards_below_minimum_and_draws_at_minimum() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    let backend = TestBackend::new(11, 4);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
    let norm = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(norm.contains("Terminal too small (min. 12x5 required)"));

    let mut app = test_app();
    let mut terminal = Terminal::new(TestBackend::new(12, 5)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(!text.contains("Terminal too small"));
    assert_eq!(app.terminal_area, Rect::new(0, 0, 12, 5));
}

#[test]
fn interview_questions_reach_the_dock_and_leave_the_canvas_and_draft_intact() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("Retain this draft 👩‍💻");
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((42, serde_json::from_value(serde_json::json!({"id":"scope","context":"Scope affects timing.","question":"Which scope?","options":[{"label":"Small"},{"label":"Full"}]})).unwrap()));
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.interview_visible());
    assert!(app.graph_area.is_some());
    // Dismissing focus leaves the question in the dock and keeps the canvas
    // and background draft intact.
    app.key(key_press(KeyCode::Esc));
    assert!(!app.interview_visible());
    // The question is the queue head on its own: no key opens a layer to show
    // it, and the dock paints it over the composer.
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(
        text.contains("Which scope?"),
        "question never reached the dock: {text}"
    );
    // On the canvas `d` opens no layer: the decision is already on screen, so
    // the key that used to summon one is only a key.
    app.key(key_press(KeyCode::Char('d')));
    assert_eq!(
        app.input.text, "Retain this draft 👩‍💻",
        "a key that no longer opens anything still wrote into the draft"
    );
    assert!(app.picker.is_none() && app.help.is_none());
    assert!(app.graph_area.is_some(), "the canvas left the screen");
}

#[test]
fn agent_canvas_remains_available_in_every_workflow_phase() {
    use ratatui::{Terminal, backend::TestBackend};

    for phase in ["interview", "planning", "review", "executing", "done"] {
        for width in [84, 120] {
            let mut app = test_app();
            app.view.workflow_phase = Some(phase.into());
            app.input.insert_str("unsent draft");
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert!(app.graph_area.is_some(), "{phase}");
            assert!(!app.interview_visible(), "{phase}");
            app.key(event::KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert_eq!(app.navigation.background_focus, Focus::Graph, "{phase}");
            assert!(app.graph_area.is_some(), "{phase}");
            assert_eq!(app.input.text, "unsent draft");
        }
    }
}

#[test]
fn ac_resp_01_app_draw_main_compact_switch_at_84_cols() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    app.set_focus(Focus::Chat);
    let backend = TestBackend::new(84, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
    assert!(text.contains("> antislop"));
    assert!(text.contains("00:00"));
    assert!(text.contains("i type"));

    // Switch to Focus::Graph
    app.set_focus(Focus::Graph);
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
    assert!(text.contains("> antislop"));
    assert!(text.contains("00:00"));
    assert!(text.contains("i type"));
}

#[test]
fn ac_resp_02_app_draw_main_wide_split_at_120_cols() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    app.view.idle = true;
    let backend = TestBackend::new(120, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
    assert!(text.contains("ready"));
    assert!(text.contains("antislop"));
    assert!(!text.contains("See the whole plan."), "{text}");
    assert!(!text.contains("Dependencies on the left"), "{text}");
}

#[test]
fn app_draw_transcript_empty_state() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    app.open_details("conversation".into());
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
    app.set_focus(Focus::Chat);
    assert!(app.view.transcript.is_empty());
    let mut terminal = Terminal::new(TestBackend::new(220, 30)).unwrap();
    for focus in [NavigationFocus::Composer, NavigationFocus::Navigation] {
        app.navigation.focus = focus;
        terminal
            .draw(|frame| {
                app.draw(frame);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
        assert!(text.contains("No messages in this conversation"));
        if focus == NavigationFocus::Composer {
            assert!(!text.contains("Press i"), "{text}");
            assert!(
                text.contains("Press Esc before : to open the palette or M to pick rigor"),
                "{text}"
            );
        } else {
            assert!(
                text.contains("Press i to write a message")
                    && text.contains("M to pick rigor, or : to open the palette"),
                "{text}"
            );
        }
    }
}

fn rendered_editor_viewport(app: &App, buffer: &ratatui::buffer::Buffer, comment: bool) -> Rect {
    if !comment {
        return app.direction_input_area;
    }
    let title = if comment { "comment on" } else { "Give" };
    let top = (buffer.area.top()..buffer.area.bottom())
        .find(|&y| {
            let row: String = (buffer.area.left()..buffer.area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect();
            row.contains(title)
        })
        .unwrap_or_else(|| {
            panic!(
                "missing editor title {title:?} in {:?}: {}",
                buffer.area,
                buffer
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
            )
        });
    let left = (buffer.area.left()..buffer.area.right())
        .find(|&x| matches!(buffer[(x, top)].symbol(), "╭" | "┌" | "+"))
        .expect("left frame corner");
    let right = (left + 1..buffer.area.right())
        .rev()
        .find(|&x| matches!(buffer[(x, top)].symbol(), "╮" | "┐" | "+"))
        .expect("right frame corner");
    let bottom = (top + 1..buffer.area.bottom())
        .find(|&y| matches!(buffer[(left, y)].symbol(), "╰" | "└" | "+"))
        .expect("bottom frame corner");
    let text_top = top + 1 + u16::from(comment); // Skip the comment prompt.
    Rect::new(left + 1, text_top, right - left - 1, bottom - text_top)
}

#[test]
fn ac_edit_exact_width_chat_and_comment_cursor_stays_inside_inner_viewport() {
    use ratatui::{Terminal, backend::TestBackend};
    use unicode_segmentation::UnicodeSegmentation;

    for comment in [false, true] {
        let mut app = test_app();
        app.key(key_press(KeyCode::Char('i')));
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        for (width, height) in [(60, 12), (100, 30), (60, 12), (12, 5), (60, 12)] {
            terminal.backend_mut().resize(width, height);
            terminal.autoresize().unwrap();
            // The comment overlay deliberately does not open below its minimum height.
            if comment && height < 6 {
                continue;
            }
            if !comment || app.editor.is_some() {
                let draft = if comment {
                    app.editor.as_ref().unwrap().input.text.clone()
                } else {
                    app.input.text.clone()
                };
                terminal.draw(|frame| app.draw(frame)).unwrap();
                let viewport = rendered_editor_viewport(&app, terminal.backend().buffer(), comment);
                assert!(viewport.contains(terminal.get_cursor_position().unwrap()));
                assert_eq!(
                    if comment {
                        &app.editor.as_ref().unwrap().input.text
                    } else {
                        &app.input.text
                    },
                    &draft
                );
            }
            app.input = InputBuffer::default();
            app.editor = comment.then(|| Editor {
                diff_anchor: None,
                target: "worker:t1".into(),
                input: InputBuffer::default(),
            });
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let viewport = rendered_editor_viewport(&app, terminal.backend().buffer(), comment);
            for text in [
                "a".repeat(usize::from(viewport.width - 1)),
                "b".repeat(usize::from(viewport.width)),
                "c".repeat(58),
                format!(
                    "{}👩‍💻e\u{301}漢🙂",
                    "d".repeat(usize::from(viewport.width - 1))
                ),
            ] {
                if comment {
                    app.editor.as_mut().unwrap().input = InputBuffer::with_text(&text);
                } else {
                    app.input = InputBuffer::with_text(&text);
                }
                for key in [
                    None,
                    Some(KeyCode::Left),
                    Some(KeyCode::Right),
                    Some(KeyCode::Up),
                    Some(KeyCode::Down),
                ] {
                    if let Some(key) = key {
                        app.key(event::KeyEvent::new(key, KeyModifiers::NONE));
                    }
                    terminal.draw(|frame| app.draw(frame)).unwrap();
                    let viewport =
                        rendered_editor_viewport(&app, terminal.backend().buffer(), comment);
                    let cursor = terminal.get_cursor_position().unwrap();
                    assert!(
                        viewport.contains(cursor),
                        "cursor {cursor:?} outside actual editor {viewport:?}"
                    );
                    let input = if comment {
                        &app.editor.as_ref().unwrap().input
                    } else {
                        &app.input
                    };
                    assert_eq!(input.text, text);
                    assert!(
                        input
                            .text
                            .grapheme_indices(true)
                            .any(|(i, _)| i == input.cursor)
                            || input.cursor == input.text.len()
                    );
                    assert!(
                        matches!(
                            terminal.backend().buffer()[(viewport.right(), cursor.y)].symbol(),
                            "│" | "|"
                        ) || !comment,
                        "right border {:?}, comment={comment}, viewport={viewport:?}, cursor={cursor:?}",
                        terminal.backend().buffer()[(viewport.right(), cursor.y)].symbol()
                    );
                }
            }
        }
    }
}

#[test]
fn ac_resp_app_draw_picker_visible_and_reversed_at_60x12() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    let mut picker = Picker::new(Kind::Commands);
    let items = picker.items(&app.view);
    picker.selected = items.len() - 1;
    app.picker = Some(picker);

    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let last_label = &items[items.len() - 1].0;
    let last_word = last_label.split_whitespace().next().unwrap();

    let mut found_reversed = false;
    for y in 0..12 {
        let row: String = (0..60).map(|x| buffer[(x, y)].symbol()).collect();
        if row.contains(last_word) {
            for x in 0..60 {
                if buffer[(x, y)].modifier.contains(Modifier::REVERSED)
                    || buffer[(x, y)].bg == theme::ayu::SELECTION
                {
                    found_reversed = true;
                    break;
                }
            }
        }
    }
    assert!(
        found_reversed,
        "Last picker item must be visible and reversed in App::draw at 60x12"
    );
}

#[test]
fn ac_help_app_draw_all_shortcuts_accessible_at_60x12() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut app = test_app();
    app.input = InputBuffer::with_text("draft message to preserve");
    app.show_help(Help::Chat);

    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).unwrap();

    // 1. Initial page (scroll = 0): review first set of shortcuts and full descriptions
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();

    let buffer1 = terminal.backend().buffer();
    let text1: String = buffer1.content.iter().map(|c| c.symbol()).collect();

    // Check shortcuts and their full descriptions
    assert!(text1.contains("send to the displayed recipient"));
    assert!(text1.contains("newline in draft"));
    assert!(text1.contains("line in draft"));
    assert!(text1.contains("scroll conversation"));

    // 2. Navigate/scroll help down and review modal isolation
    let bottom = app.help_max_scroll();
    for _ in 0..bottom {
        app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    assert_eq!(
        app.help_scroll, bottom,
        "Help should scroll down to max_scroll"
    );
    assert_eq!(
        app.input.text, "draft message to preserve",
        "Help navigation must not modify underlying input draft"
    );

    // 3. Scrolled view: review subsequent shortcuts and complete descriptions
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();

    let buffer2 = terminal.backend().buffer();
    let mut text2: String = buffer2.content.iter().map(|c| c.symbol()).collect();
    // Additional help entries may move a shortcut off the last page.
    for _ in 0..bottom {
        app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        text2.extend(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol()),
        );
    }

    assert!(text2.contains("line start / end"));
    assert!(text2.contains("delete to start / end of line"));
    assert!(text2.contains("attach an image from the system clipboard"));
    assert!(text2.contains("remove the latest pending image"));
    assert!(text2.contains("cancel work"));
    assert!(text2.contains("pause / continue"));
    assert!(text2.contains("always sent as chat"));
    assert!(text2.contains("search conversation"));
    assert!(text2.contains("command palette"));
    assert!(text2.contains("close composer and retain draft"));

    // 4. Review End followed by Down, PageDown, Up (clamping and no overflow panic)
    let max_scroll = app.help_max_scroll();
    assert!(max_scroll >= 8);

    app.key(event::KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);

    // Down at bottom stays clamped to max_scroll without integer overflow
    app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);

    // PageDown at bottom stays clamped to max_scroll without integer overflow
    app.key(event::KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);

    // Up immediately decrements to max_scroll - 1 without deadlock
    app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll - 1);

    // 5. Review resizing clamps stored help scroll
    let mut terminal_tall = Terminal::new(TestBackend::new(60, 24)).unwrap();
    terminal_tall
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    assert!(app.help_max_scroll() < max_scroll);
    assert_eq!(
        app.help_scroll,
        app.help_max_scroll(),
        "Resizing must clamp stored scroll to new max_scroll"
    );

    // Resize back to 60x12
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();
    assert_eq!(app.help_max_scroll(), max_scroll);

    // 6. Graph help at 60x12: review long filter relation description is fully accessible without clipping
    app.show_help(Help::Graph);
    let mut text_graph = String::new();
    for scroll in 0..=app.help_max_scroll() {
        app.help_scroll = scroll;
        terminal.draw(|frame| app.draw(frame)).unwrap();
        text_graph.extend(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol()),
        );
    }
    assert!(text_graph.contains("show / hide"));
    assert!(text_graph.contains("dependencies"));
    assert!(text_graph.contains("review"));
    assert!(text_graph.contains("messages"));
    assert!(text_graph.contains("supervision"));

    // 7. Modal dismissal and draft preservation
    app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.help.is_none(), "Esc must close help modal");
    assert_eq!(
        app.input.text, "draft message to preserve",
        "Closing help modal must preserve the input draft"
    );
}

#[test]
fn ac_resp_app_draw_progress_overlay_collision_free() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    // 1. Render App with active progress in wide mode (100x30)
    let mut app = test_app();
    app.view.activity = Some("compiling tests".into());
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "working".into(),
        ..view::TaskRow::default()
    }];
    app.set_focus(Focus::Graph);
    app.selected = ORCHESTRATOR.into();

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            app.draw(frame);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
    // Progress overlay renders with "now" title and doesn't obscure orchestrator
    assert!(!text.contains(" now "));
    assert!(text.contains("orchestrator") || text.contains(ORCHESTRATOR));

    // Review orchestrator node cells remain intact in the buffer
    let mut orchestrator_visible = false;
    for y in 0..30 {
        let row: String = (0..100).map(|x| buffer[(x, y)].symbol()).collect();
        if row.contains("orchestrator") || row.contains(ORCHESTRATOR) {
            orchestrator_visible = true;
            break;
        }
    }
    assert!(orchestrator_visible, "Selected node must remain visible");

    // 2. Compact render with tiny inner area where all overlay placements collide
    // The overlay is only hidden when the viewport is too small for it
    let mut app_compact = test_app();
    app_compact.view.activity = Some("very long activity line".into());
    app_compact.view.tasks = app.view.tasks.clone();
    app_compact.set_focus(Focus::Graph);
    app_compact.select_node(ORCHESTRATOR.into());

    // Create a fake test terminal where inner area forces collision
    let backend_tiny = TestBackend::new(60, 12);
    let mut term_tiny = Terminal::new(backend_tiny).unwrap();
    term_tiny
        .draw(|frame| {
            app_compact.draw(frame);
        })
        .unwrap();

    let tiny_buf = term_tiny.backend().buffer();
    let tiny_text: String = tiny_buf.content.iter().map(|c| c.symbol()).collect();
    // Even at 60x12 in graph focus, the selected node remains visible
    assert!(tiny_text.contains("Orchestration"));
}

#[test]
fn the_plan_opens_from_every_panel_and_rejecting_asks_for_a_reason() {
    let mut app = test_app();
    app.view.plan = Some("p1".into());
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "proposed".into(),
        ..view::TaskRow::default()
    }];
    app.key(key_press(KeyCode::Char('p')));
    assert!(app.plan_view.is_some(), "p opens the plan");
    app.plan_view = None;
    // A retained draft does not take the shortcut outside the composer.
    app.input.insert_char('x');
    app.key(key_press(KeyCode::Char('p')));
    assert!(app.plan_view.is_some());
    assert_eq!(app.input.text, "x");

    app.view.session_branch = Some("feature/plan-ui".into());
    assert_eq!(app.session_subject("·"), "plan ui");
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text = terminal_text(&terminal);
    assert!(text.contains("> antislop") && text.contains("feature/plan-ui"));
    assert!(text.contains("W comment plan") && text.contains("Esc back"));
    assert_eq!(app.input.text, "x");

    app.handle_plan_action(PlanAction::Reject);
    let editor = app.editor.as_ref().expect("a reason editor opens");
    assert_eq!(editor.target, "reject:p1");
    // An empty reason may be submitted; the plan view closes.
    app.submit_comment();
    assert!(app.plan_view.is_none());
    assert!(app.editor.is_none());

    // Nothing to reject once the plan is decided.
    let mut decided = test_app();
    decided.view.plan = Some("p1".into());
    decided.handle_plan_action(PlanAction::Reject);
    assert!(decided.editor.is_none());
}

#[test]
fn chat_shows_sent_datetime_and_hides_interview_and_message_identifiers() {
    for question_id in [
        "f9ada472b97",
        "scope-confirmation-a6894657-4111-42bc-bac2-246e0c777f16",
    ] {
        let sent_at = 1_700_000_000_000_i64;
        let mut app = test_app();
        let event = serde_json::json!({"seq":1019,"kind":"message","created_ms":sent_at,"payload":{
            "author":"user","seq":4,
            "text":format!("Interview answer ({question_id})\nQuestion: Confirm scope?\nAnswer: Confirm scope 👩‍💻")
        }});
        app.view.apply(&event);
        assert_eq!(app.view.messages[0].sent_at, Some(sent_at));
        assert_eq!(app.view.messages[0].id, "m1019");
        assert!(!app.view.messages[0].text.contains(question_id));
        assert!(app.view.messages[0].text.contains("Confirm scope 👩‍💻"));
        for width in [100, 50, 12] {
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal
                .draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(false, false)))
                .unwrap();
            let rendered: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(!rendered.contains(question_id));
            assert!(!rendered.contains("m1019"));
            if width >= 50 {
                assert!(rendered.contains("2023-"), "{rendered}");
                assert!(rendered.contains(":20"), "{rendered}");
            }
        }
        app.view.apply(
            &serde_json::json!({"seq":1020,"kind":"message","created_ms":sent_at+1000,"payload":{
                "author":"orchestrator","text":"Scope confirmed"
            }}),
        );
        app.view.apply(&serde_json::json!({"seq":1021,"kind":"mail","created_ms":sent_at+2000,"payload":{
            "id":7,"sender":"user","recipient":"orchestrator","kind":"agent_work","text":"Continue"
        }}));
        assert_eq!(app.view.messages[1].sent_at, Some(sent_at + 1000));
        assert_eq!(app.view.messages[2].sent_at, Some(sent_at + 2000));
        let mut replay = view::View::default();
        replay.apply(&event);
        assert_eq!(replay.messages[0].sent_at, Some(sent_at));
    }
}

#[test]
fn transcript_cache_reuses_rows_and_matches_fresh_layout() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    for i in 0..40 {
        app.view.cards.push(TranscriptCard::Message(MessageEntry {
            id: i.to_string(),
            sent_at: None,
            sender: "You".into(),
            target: "orchestrator".into(),
            text: format!("message {i}: {}", "👩‍💻 e\u{301} tekst ".repeat(20)),
            state: "sent".into(),
            kind: "user".into(),
        }));
    }
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let theme = Theme::new(true, false);
    let draw = |app: &mut App, term: &mut Terminal<TestBackend>, theme: &Theme| {
        term.draw(|frame| app.draw_transcript(frame, frame.area(), theme))
            .unwrap();
        term.backend().buffer().clone()
    };
    draw(&mut app, &mut term, &theme);
    draw(&mut app, &mut term, &theme);
    assert!(app.transcript_layout.retained_rows() <= 4096);
    if let TranscriptCard::Message(msg) = &mut app.view.cards[39] {
        msg.text.push_str(" updated");
        msg.state = "answered".into();
    }
    draw(&mut app, &mut term, &theme);
    assert!(app.transcript_layout.retained_rows() <= 4096);
    for (scroll, found, theme) in [
        (0, None, theme),
        (15, None, theme),
        (usize::MAX, Some(20), theme),
        (usize::MAX, None, Theme::new(false, true)),
    ] {
        app.scroll = scroll;
        app.found = found;
        let cached = draw(&mut app, &mut term, &theme);
        let settled_scroll = app.scroll;
        app.transcript_layout = TranscriptLayout::default();
        app.scroll = settled_scroll;
        assert_eq!(cached, draw(&mut app, &mut term, &theme));
    }
    term.resize(Rect::new(0, 0, 40, 16)).unwrap();
    let cached = draw(&mut app, &mut term, &theme);
    app.transcript_layout = TranscriptLayout::default();
    assert_eq!(cached, draw(&mut app, &mut term, &theme));
    app.view.cards.truncate(1);
    draw(&mut app, &mut term, &theme);
    assert_eq!(app.transcript_layout.entries.len(), 1);
    app.view.cards.push(TranscriptCard::Comment {
        sent_at: None,
        id: 7,
        target: "plan".into(),
        text: "please fix".into(),
        status: "open".into(),
    });
    app.view.comments.insert(
        7,
        view::Comment {
            id: 7,
            plan_id: None,
            target: "plan".into(),
            text: "please fix".into(),
            status: "open".into(),
        },
    );
    app.scroll = 0;
    draw(&mut app, &mut term, &theme);
    app.view.comment_progress.insert(
        7,
        view::CommentProgress {
            state: "failed".into(),
            error: Some("retry needed".into()),
        },
    );
    let cached = draw(&mut app, &mut term, &theme);
    let text: String = cached.content.iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains("retry needed"));
    app.transcript_layout = TranscriptLayout::default();
    assert_eq!(cached, draw(&mut app, &mut term, &theme));
    app.conversation = "other".into();
    app.view.cards.clear();
    draw(&mut app, &mut term, &theme);
    assert!(app.transcript_layout.entries.is_empty());
}

#[test]
fn transcript_row_cache_stays_bounded_while_history_keeps_growing() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    for i in 0..1500 {
        app.view.cards.push(TranscriptCard::Message(MessageEntry {
            id: i.to_string(),
            sent_at: None,
            sender: "You".into(),
            target: "orchestrator".into(),
            text: format!("entry {i} {}", "wrapped text ".repeat(8)),
            state: "sent".into(),
            kind: "user".into(),
        }));
    }
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(true, false)))
        .unwrap();
    assert_eq!(app.view.cards.len(), 1500);
    assert_eq!(app.transcript_layout.entries.len(), 1500);
    assert!(app.transcript_layout.retained_rows() <= 4096);
    assert!(app.transcript_layout.cached_entries() <= 1024);
    let stored = app.transcript_layout.stores;
    terminal
        .draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(true, false)))
        .unwrap();
    // Cards outside the viewport keep their heights and are not wrapped again.
    assert!(app.transcript_layout.stores - stored <= 24);
}

#[test]
fn transcript_zero_area_preserves_viewport_state() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    app.scroll = 7;
    app.text_area = Some(Rect::new(1, 2, 3, 4));
    let area = Rect::new(0, 0, 0, 10);
    let mut term = Terminal::new(TestBackend::new(10, 10)).unwrap();
    term.draw(|frame| app.draw_transcript(frame, area, &Theme::new(true, false)))
        .unwrap();
    assert_eq!(app.scroll, 7);
    assert_eq!(app.text_area, Some(Rect::new(1, 2, 3, 4)));
}

#[test]
fn transcript_narrow_area_renders_legacy_rows_safely() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    app.view.transcript.push(view::Entry {
        style: Style::default(),
        text: "legacy transcript".into(),
    });
    let area = Rect::new(0, 0, 2, 1);
    let mut term = Terminal::new(TestBackend::new(2, 1)).unwrap();
    term.draw(|frame| app.draw_transcript(frame, area, &Theme::new(false, true)))
        .unwrap();
    assert_eq!(app.text_area, Some(Rect::new(0, 0, 1, 1)));
    assert_eq!(term.backend().buffer().content.len(), 2);
}

#[test]
fn transcript_workflow_fallback_replaces_empty_message() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    app.view.workflow_phase = Some("interview".into());
    let mut term = Terminal::new(TestBackend::new(70, 20)).unwrap();
    term.draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(true, false)))
        .unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("Phase 1/3: Interview and requirements"));
    assert!(!text.contains("No messages in this conversation"));
}

#[test]
fn scope_confirmation_card_shows_the_complete_requirements_summary() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    let summary =
        "Build the import flow. Acceptance: preserve duplicate rows and report rejected records.";
    app.view.apply(&serde_json::json!({
        "seq": 1,
        "kind": "workflow",
        "payload": {
            "phase": "interview",
            "summary": summary
        }
    }));
    app.view.apply(&serde_json::json!({
        "seq": 2,
        "kind": "user_decision_requested",
        "payload": {
            "id": "scope-confirmation-test",
            "context": "Planning must use this scope.",
            "question": "Do you confirm this scope so planning can begin?",
            "options": [
                {"label": "Confirm scope", "description": "Proceed to planning."},
                {"label": "Request changes", "description": "Continue the interview."}
            ]
        }
    }));
    app.view.apply(&serde_json::json!({
        "seq": 3,
        "kind": "scope_confirmation_requested",
        "payload": {"summary": summary}
    }));
    assert_eq!(
        app.view.scope_confirmation_summary.as_deref(),
        Some(summary)
    );
    assert_eq!(
        app.view.interview_question.as_ref().unwrap().1.context,
        "Planning must use this scope."
    );

    let mut terminal = Terminal::new(TestBackend::new(120, 60)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .flat_map(|cell| cell.symbol().chars())
        .filter(|character| !character.is_whitespace())
        .collect();
    assert!(screen.contains("Buildtheimportflow."));
    assert!(screen.contains("preserveduplicaterows"));
    assert!(screen.contains("rejectedrecords."));
    assert!(screen.contains("Doyouconfirmthisscope"));
    assert!(screen.contains("planningcanbegin?"));
    assert!(
        app.interview_visible(),
        "the pending scope confirmation autofocuses so the user can act immediately"
    );

    // The scope decision spans both panels with margins and starts at the
    // beginning of a long summary. The wheel must scroll the modal only.
    let summary = (0..80)
        .map(|index| format!("REQ{index:03} preserve rows 👩‍💻e\u{301}\n"))
        .collect::<String>();
    app.input = InputBuffer::with_text("chat draft");
    app.set_focus(Focus::Graph);
    for (width, height) in [(120, 24), (84, 16)] {
        app.view.scope_confirmation_summary = Some(format!("{summary}Width {width}"));
        app.view.after += 1;
        app.sync_interview();
        let active = app.active_conversation_key();
        app.interview_forms.get_mut(&active).unwrap().visible = false;
        terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let preview = || {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        assert!(preview().contains("REQ000"));
        let area = app
            .direction_choices
            .iter()
            .find(|(_, action)| matches!(action, render::direction::Action::Review))
            .unwrap()
            .0;
        let offset_before_review = app.offset;
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: area.x + 1,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let scrolled: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(!scrolled.contains("REQ000"));
        assert!(
            !app.interview_visible(),
            "reading scope does not steal keyboard focus"
        );
        assert_eq!(app.offset, offset_before_review);
        assert_eq!(app.input.text, "chat draft");
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: area.x + 1,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        app.run_workflow(Command::InterviewQuestion);
        app.interview_forms.get_mut(&active).unwrap().input =
            InputBuffer::with_text("decision draft 👩‍💻e\u{301}");
        terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let screen = |terminal: &Terminal<TestBackend>| -> String {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect()
        };
        let initial = screen(&terminal);
        assert!(initial.contains("REQ000"));
        assert!(initial.contains("PgUp/PgDn / Mouse wheel"));
        assert!(initial.contains("👩‍💻"));
        assert!(initial.contains("e\u{301}"));
        let left = app.direction_area.x;
        let right = app.direction_area.right() - 1;
        let title_row = app.direction_area.y;
        let bottom = app.direction_input_area.y - 1;
        assert!(left > 0 && right < width - 1, "side margins stay visible");
        assert!(title_row > 0 && bottom < height - 1);
        assert!(
            right - left > width * 3 / 4,
            "question extension spans the dock"
        );
        let offset = app.offset;
        let chat_scroll = app.scroll;
        let wheel = |kind| event::MouseEvent {
            kind,
            column: right - 1,
            row: height / 2,
            modifiers: KeyModifiers::NONE,
        };
        let mut visited = initial.clone();
        for _ in 0..40 {
            app.mouse(wheel(MouseEventKind::ScrollDown));
            terminal.draw(|frame| app.draw(frame)).unwrap();
            visited.push_str(&screen(&terminal));
        }
        for index in 0..80 {
            assert!(visited.contains(&format!("REQ{index:03}")));
        }
        assert!(screen(&terminal).contains("Confirm scope"));
        for _ in 0..40 {
            app.mouse(wheel(MouseEventKind::ScrollUp));
            terminal.draw(|frame| app.draw(frame)).unwrap();
        }
        assert!(screen(&terminal).contains("REQ000"));
        assert!(!screen(&terminal).contains("REQ079"));
        assert_eq!(app.offset, offset);
        assert_eq!(app.scroll, chat_scroll);
        assert_eq!(app.input.text, "chat draft");
        assert_eq!(
            app.interview_forms[&active].input.text,
            "decision draft 👩‍💻e\u{301}"
        );

        let form = app.interview_forms[&active].clone();
        app.help = Some(palette::Help::Chat);
        app.mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.interview_forms[&active], form);
        app.help = None;
        app.picker = Some(Picker::new(Kind::Commands));
        app.mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.interview_forms[&active], form);
        app.picker = None;

        app.key(key_press(KeyCode::PageDown));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!screen(&terminal).contains("REQ000"));
        app.key(key_press(KeyCode::PageUp));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(screen(&terminal).contains("REQ000"));
        app.key(key_press(KeyCode::Down));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(
            screen(&terminal).contains("Request changes"),
            "selected={} visible={} {}",
            app.interview_forms[&active].selected,
            app.interview_visible(),
            screen(&terminal)
        );
        assert_eq!(app.interview_forms[&active].selected, 1);
        app.interview_forms.get_mut(&active).unwrap().selected = 0;
    }
}

#[test]
fn the_chat_shows_that_the_orchestrator_is_sending_then_thinking() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut app = test_app();
    app.open_details("conversation".into());
    app.navigation
        .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view
        .cards
        .push(view::TranscriptCard::Message(view::MessageEntry {
            id: "m1".into(),
            sent_at: None,
            sender: "You".into(),
            target: "orchestrator".into(),
            text: "build it".into(),
            state: "sent".into(),
            kind: "user".into(),
        }));
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let screen = |app: &mut App, term: &mut Terminal<TestBackend>| -> String {
        term.draw(|f| app.draw(f)).unwrap();
        term.backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect()
    };
    assert!(!screen(&mut app, &mut term).contains("orchestrator sending"));

    app.sending = true;
    assert!(screen(&mut app, &mut term).contains("orchestrator sending…"));

    app.sending = false;
    app.view.activity = Some("orchestrator: exec ls".into());
    let thinking = screen(&mut app, &mut term);
    // Agent updates show in the graph's "now" box only, not above the input.
    assert!(!thinking.contains(" now "));
    assert_eq!(thinking.matches("orchestrator: exec ls").count(), 1);

    // Between the daemon taking the message and the turn starting.
    app.view.activity = None;
    app.view.idle = false;
    assert!(screen(&mut app, &mut term).contains("waiting for the orchestrator to start"));
    app.view.idle = true;
    assert!(!screen(&mut app, &mut term).contains("orchestrator thinking"));
}

#[test]
fn a_stopped_step_can_be_unblocked_from_a_key_or_command() {
    let mut app = test_app();
    app.view.plan = Some("p1".into());
    let task = |id: &str, status: &str| view::TaskRow {
        id: id.into(),
        title: format!("Task {id}"),
        status: status.into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        reason: Some("the reviewer repeated itself".into()),
        ..view::TaskRow::default()
    };
    app.view.tasks = vec![task("t1", "approved")];
    app.selected = "worker:t1".into();
    app.run_workflow(Command::TaskActions);
    assert!(app.unblock.is_none());
    assert!(
        app.notice
            .as_deref()
            .unwrap()
            .contains("nothing to unblock")
    );

    app.view.tasks = vec![
        task("t1", "approved"),
        task("t2", "needs_user"),
        task("t3", "skipped"),
    ];
    // The first stopped step that is not just skipped comes first.
    app.run_workflow(Command::TaskActions);
    assert_eq!(app.unblock.as_ref().unwrap().task, "t2");
    app.key(key_press(KeyCode::Esc));
    assert!(app.unblock.is_none());
    app.open_unblock(Some("t3".into()));
    assert_eq!(app.unblock.as_ref().unwrap().task, "t3");
    app.key(key_press(KeyCode::Esc));

    // The graph key acts on the selected step.
    app.view.tasks.push(task("t4", "failed"));
    app.set_focus(Focus::Graph);
    app.selected = "reviewer:t4".into();
    // Stage Blocked keeps the graph visible: nothing is running.
    app.key(key_press(KeyCode::Char('u')));
    assert_eq!(app.unblock.as_ref().unwrap().task, "t4");

    // A choice that takes a hint opens the editor for it.
    app.key(key_press(KeyCode::Char('1')));
    assert!(app.unblock.is_none());
    assert_eq!(
        app.editor.as_ref().unwrap().target,
        "unblock:retry_with_guidance:p1:t4"
    );
    app.editor = None;
}

#[test]
fn workbench_recovery_shortcut_uses_the_open_task_even_when_graph_selection_differs() {
    let mut app = test_app();
    app.view.plan = Some("p1".into());
    app.view.tasks = vec![view::TaskRow {
        id: "task-open".into(),
        title: "Open task".into(),
        status: "failed".into(),
        reason: Some("raw worker failure".into()),
        ..view::TaskRow::default()
    }];
    app.selected = "worker:other-task".into();
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:task-open".into());
    app.details = Some(Details::new("worker:task-open".into()));

    app.key(key_press(KeyCode::Char('u')));

    let unblock = app.unblock.as_ref().expect("recovery actions opened");
    assert_eq!(unblock.task, "task-open");
    assert_eq!(unblock.reason, "raw worker failure");
}

#[test]
fn workbench_summary_shows_task_goal_and_keeps_recovery_in_its_dialog() {
    let mut app = test_app();
    app.view.plan = Some("p1".into());
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "Storage".into(),
        goal: "Keep uploaded files available 👩‍💻".into(),
        status: "failed".into(),
        reason: Some("raw cause line one\nraw cause line two".into()),
        ..view::TaskRow::default()
    }];
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.details = Some(Details::new("worker:t1".into()));
    app.details.as_mut().unwrap().task = Some(serde_json::json!({
        "spec": {
            "id":"t1","title":"Storage","goal":"Keep uploaded files available",
            "change_kind":"code","kind":"implementation",
            "acceptance_criteria": [{"id":"C1","text":"Files stay available"}]
        },
        "checks": [{"id":"C1","state":"settled","status":"ok"}]
    }));
    app.view.agents.insert(
        "worker:t1".into(),
        view::Agent {
            provider: "codex".into(),
            effort: Some("high".into()),
            busy_ms: 60_000,
            turns: 1,
            reported: 1,
            tokens_in: Some(20),
            tokens_out: Some(5),
            ..Default::default()
        },
    );
    let theme = Theme::new(true, false);
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let rows = |terminal: &Terminal<TestBackend>| {
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    };
    let area = app.workbench_areas.content;
    let tab_y = app.workbench_tabs[0].0.y + 1;
    let row = |y| {
        (area.x + 2..area.right() - 2)
            .map(|x| terminal.backend().buffer()[(x, y)].symbol())
            .collect::<String>()
    };
    let tabs = row(tab_y);
    assert!(tabs.starts_with(" 1 Summary "));
    assert!(tabs.contains("codex · default model · high"));
    assert!(tabs.contains("check "));
    assert!(tabs.ends_with(&format!("busy {}", view::duration(60_000))));
    assert!(!tabs.contains("tokens"));
    assert!(row(tab_y + 1).trim().is_empty());
    assert!(row(tab_y + 2).starts_with("Keep uploaded files available 👩‍💻"));
    let summary = rows(&terminal);
    assert!(!summary.contains("Available actions"));
    assert!(!summary.contains("Raw stop reason"));
    app.key(key_press(KeyCode::Char('u')));
    let unblock = app.unblock.as_ref().expect("recovery dialog opened");
    assert_eq!(unblock.reason, "raw cause line one\nraw cause line two");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let recovery = rows(&terminal);
    assert!(recovery.contains("Task actions t1"));
    assert!(recovery.contains("raw cause line one "));
    assert!(recovery.contains("raw cause line two "));
    assert!(recovery.contains("Retry with a hint for the worker"));
    app.unblock = None;

    app.navigation.target = WorkbenchTarget::Session;
    app.details = Some(Details::new("conversation".into()));
    app.view.apply(&serde_json::json!({"seq":8,"kind":"session_completed","payload":{"branch":"antislop/session/final","summary":"Delivered all requested work"}}));
    app.view.apply(&serde_json::json!({"seq":9,"kind":"session_action_result","payload":{"action":"create_pr","result":{"status":"failed","details":"gh: authentication failed"}}}));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let completion = rows(&terminal);
    for expected in [
        "Session completion",
        "antislop/session/final",
        "Create PR",
        "Merge with main",
        "Continue work",
        "failed: gh: authentication failed",
    ] {
        assert!(
            completion.contains(expected),
            "missing {expected:?}: {completion:?}"
        );
    }
    app.details.as_mut().unwrap().scroll = usize::MAX;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(rows(&terminal).contains("Delivered all requested work"));
}

#[test]
fn workbench_completion_key_marks_the_selected_action_as_pending_for_this_session() {
    let mut app = test_app();
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Session;
    app.details = Some(Details::new("conversation".into()));
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![
            serde_json::json!({"seq":1,"kind":"session_completed","payload":{"branch":"feature/final","summary":"Finished"}}),
        ],
        idle: true,
        observer: false,
    });
    assert_eq!(
        app.input_owner(input_owner::InputKind::Key),
        input_owner::InputOwner::Decision,
        "a finished session asks like every other decision"
    );

    app.key(key_press(KeyCode::Char('2')));
    let TranscriptCard::Completion { actions, .. } = app.view.cards.last().unwrap() else {
        panic!("completion card remains the source of action state");
    };
    assert!(
        actions.iter().all(|action| action.result.is_none()),
        "a digit raises the option and Enter confirms it"
    );
    app.key(key_press(KeyCode::Enter));

    let TranscriptCard::Completion {
        actions, selected, ..
    } = app.view.cards.last().unwrap()
    else {
        panic!("completion card remains the source of action state");
    };
    assert_eq!(*selected, 1);
    assert_eq!(
        actions
            .iter()
            .filter(|action| matches!(
                action.result,
                Some(crate::lean::daemon::SessionActionResult::Queued { .. })
            ))
            .map(|action| action.kind)
            .collect::<Vec<_>>(),
        vec![crate::lean::daemon::SessionActionKind::CreatePr],
        "the second key runs the second action of the new order"
    );
}

#[test]
fn completion_actions_expire_when_work_continues_and_return_for_the_next_completion() {
    use crate::lean::daemon::{SessionActionKind, SessionActionResult};
    // The dock shows the queue head as the question it asks, and highlights the
    // option a confirm sends. The polish the renderer applies to its own text
    // is applied to the expectation too, so this holds in ascii mode.
    let chrome = Theme::from_env();
    let question = chrome.chrome("orchestrator question \u{b7} 1 of 1");
    let highlighted = chrome.chrome("> 1. Continue work");
    let head_shown = |terminal: &Terminal<TestBackend>| {
        let screen = terminal_text(terminal);
        screen.contains(&question) && screen.contains(&highlighted)
    };
    for workbench in [false, true] {
        for resumed_by in ["acknowledgement", "replay", "failure"] {
            let mut app = test_app();
            if workbench {
                app.open_details("conversation".into());
            }
            app.input = InputBuffer::with_text("Retained draft 👩‍💻");
            let completed = |seq| serde_json::json!({"seq":seq,"kind":"session_completed","payload":{"summary":"Retained result","branch":"feature/result"}});
            app.view.apply(&completed(1));
            let mut terminal = Terminal::new(TestBackend::new(80, 40)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert!(head_shown(&terminal));
            let previous = workbench_summary::project(&app.view, "conversation");
            if resumed_by == "replay" {
                app.view.apply(&serde_json::json!({"seq":2,"kind":"message","payload":{"author":"user","text":"Continue work in this session","seq":7}}));
                app.view.apply(&serde_json::json!({"seq":3,"turn_id":"continued","kind":"turn_started","payload":{"role":"orchestrator"}}));
                app.view.apply(&serde_json::json!({"seq":4,"turn_id":"continued","kind":"turn_finished","payload":{"role":"orchestrator","status":"done"}}));
            } else {
                assert!(app.select_session_action(0));
                terminal.draw(|frame| app.draw(frame)).unwrap();
                assert!(head_shown(&terminal));
                let active = app.active_conversation_key();
                let operation_id = app.session_action_submissions[&active][&1][0]
                    .operation_id
                    .clone();
                app.apply_update(Update::SessionAction {
                    conversation: active,
                    completion: 1,
                    operation_id,
                    action: SessionActionKind::ContinueWork,
                    delivery_uncertain: resumed_by == "failure",
                    result: if resumed_by == "acknowledgement" {
                        SessionActionResult::Queued { message: 7 }
                    } else {
                        SessionActionResult::Failed {
                            details: "socket disconnected".into(),
                        }
                    },
                });
            }
            terminal.draw(|frame| app.draw(frame)).unwrap();
            if resumed_by == "failure" {
                let screen = terminal_text(&terminal);
                assert!(screen.contains(&question));
                assert!(screen.contains(&chrome.chrome("Continue work · delivery uncertain")));
                assert!(screen.contains("socket disconnected"));
                assert!(app.direction_choices.is_empty());
                assert_eq!(app.input.text, "Retained draft 👩‍💻");
                continue;
            }
            assert!(!head_shown(&terminal), "{resumed_by}");
            assert!(
                !app.select_session_action(2),
                "historical actions cannot be resubmitted"
            );
            assert!(!workbench_summary::unchanged(
                &previous,
                &app.view,
                "conversation"
            ));
            assert!(matches!(
                workbench_summary::project(&app.view, "conversation"),
                workbench_summary::Summary::Empty
            ));
            assert!(app.view.cards.iter().any(|card| matches!(card, TranscriptCard::Completion { summary, .. } if summary == "Retained result")));
            assert_eq!(app.input.text, "Retained draft 👩‍💻");
            app.view.apply(&completed(5));
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert!(head_shown(&terminal));
        }
    }
}

#[test]
fn a_cancelled_final_audit_is_recoverable_from_u_with_all_tasks_approved() {
    let mut app = test_app();
    app.view.apply(&serde_json::json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p","tasks":[{"id":"t1","title":"Work","change_kind":"none"}]}}));
    app.view.apply(&serde_json::json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"uuid","status":"approved","round":1}}));
    for event in [
        serde_json::json!({"seq":3,"turn_id":"audit","kind":"turn_started","payload":{"role":"auditor"}}),
        serde_json::json!({"seq":4,"turn_id":"audit","kind":"turn_finished","payload":{"role":"auditor","status":"cancelled","error":"agent turn cancelled"}}),
        serde_json::json!({"seq":5,"kind":"audit","payload":{"plan":"p","approved":false,"error":"agent turn cancelled"}}),
    ] {
        app.view.apply(&event);
    }
    assert!(app.view.plan_resumable());
    assert_eq!(app.view.stage(), view::Stage::Blocked);
    app.set_focus(Focus::Graph);
    app.selected = ORCHESTRATOR.into();
    app.key(key_press(KeyCode::Char('u')));
    let modal = app.unblock.take().unwrap();
    assert_eq!(modal.task, view::AUDITOR);
    assert_eq!(modal.plan, "p");
    assert_eq!(modal.reason, "agent turn cancelled");
    assert_eq!(modal.choices.len(), 1);
    assert!(!modal.choices[0].asks_text);
    assert!(modal.choices[0].label.contains("Retry the final audit"));
    app.open_unblock(Some(ORCHESTRATOR.into()));
    assert_eq!(app.unblock.take().unwrap().task, ORCHESTRATOR);
    app.view.apply(&serde_json::json!({"seq":6,"turn_id":"audit-2","kind":"turn_started","payload":{"role":"auditor"}}));
    assert!(!app.view.audit_retryable());
    app.open_unblock(Some(view::AUDITOR.into()));
    assert!(app.unblock.is_none());
    assert!(app.notice.as_ref().unwrap().contains("running"));
}

#[test]
fn the_orchestrator_actions_open_without_a_plan_and_with_an_existing_plan() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.selected = ORCHESTRATOR.into();
    for plan in [None, Some("p1".into())] {
        app.view.plan = plan;
        app.key(key_press(KeyCode::Char('u')));
        let modal = app.unblock.take().unwrap();
        assert_eq!(modal.task, ORCHESTRATOR);
        assert_eq!(modal.choices.len(), 1);
        assert_eq!(
            modal.choices[0].action,
            crate::lean::RecoveryAction::RestartAgent
        );
        assert!(!modal.choices[0].asks_text);
    }
}

#[test]
fn an_active_step_can_be_restarted_from_the_actions_menu() {
    let mut app = test_app();
    app.view.plan = Some("p1".into());
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        status: "working".into(),
        ..Default::default()
    }];
    app.selected = "worker:t1".into();
    app.set_focus(Focus::Graph);
    app.key(key_press(KeyCode::Char('u')));
    assert_eq!(app.unblock.as_ref().unwrap().task, "t1");
    app.key(key_press(KeyCode::Enter));
    assert_eq!(
        app.editor.as_ref().unwrap().target,
        "unblock:restart_agent:p1:t1"
    );
}

#[test]
fn footer_has_one_keybar_row_and_help_preserves_the_draft() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("draft");
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let hit = app
        .chrome_keys
        .iter()
        .find(|(_, code, _)| *code == KeyCode::Char('?'))
        .unwrap()
        .0;
    assert_eq!(hit.y, 48);
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: hit.x,
        row: hit.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.help, Some(Help::Graph));
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.input.text, "draft");
}

/// The footer row is the only place the canvas surface says who owns its keys,
/// so it has to name the rule that is live: the queue head takes Enter and the
/// option keys while it holds the chat surface, and the surface's own keys come
/// back as soon as the queue is empty or another surface holds the keys.
#[test]
fn the_footer_row_names_the_keys_that_are_live() {
    let theme = Theme::from_env();
    let drawn = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
    };
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    let idle = drawn(&mut app);
    assert!(
        idle.contains(&theme.chrome("enter inspect")) && idle.contains(&theme.chrome("↑ ↓ focus")),
        "an empty queue lost the surface's own keys: {idle:?}"
    );
    app.view.approvals.push(view::PendingApproval {
        request: "r1".into(),
        seq: 5,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "Allow the capture check?".into(),
        orchestrator: false,
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
    });
    app.prompt_focus = decision_queue::PromptFocus::Focused;
    let held = drawn(&mut app);
    assert!(
        held.contains(&theme.chrome("enter confirm")),
        "the row named no Enter for a head that holds it: {held:?}"
    );
    assert!(
        !held.contains(&theme.chrome("enter inspect"))
            && !held.contains(&theme.chrome("↑ ↓ focus")),
        "the row still promised keys the queued head took: {held:?}"
    );
    app.prompt_focus = decision_queue::PromptFocus::Idle;
    // The canvas holds its own Enter, so the head leaves it there and the row
    // keeps naming the surface's rule rather than a confirm that cannot happen.
    app.set_focus(Focus::Graph);
    let canvas = drawn(&mut app);
    assert!(
        canvas.contains(&theme.chrome("enter inspect"))
            && !canvas.contains(&theme.chrome("enter confirm")),
        "the row promised a confirm the canvas never gave the head: {canvas:?}"
    );
    // Back on the chat surface with a draft or an image, Enter sends on either
    // terminal, so the row names that send instead of a confirm or an inspect
    // that would drop the draft.
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    for image in [false, true] {
        if image {
            app.input.clear();
            app.image_drafts
                .insert(app.active_conversation_key(), vec!["shot.png".into()]);
        } else {
            app.input = InputBuffer::with_text("draft");
        }
        for enhanced in [true, false] {
            app.enhanced_keyboard = enhanced;
            let drafted = drawn(&mut app);
            assert!(
                drafted.contains(&theme.chrome("enter send"))
                    && !drafted.contains(&theme.chrome("enter confirm"))
                    && !drafted.contains(&theme.chrome("enter inspect")),
                "the row hid a draft's send at {enhanced}, image={image}: {drafted:?}"
            );
        }
    }
    // With nothing written, the head takes Enter back on the same terminal.
    app.image_drafts.clear();
    let empty = drawn(&mut app);
    assert!(
        empty.contains(&theme.chrome("enter confirm")),
        "an empty draft left the queued head without its Enter: {empty:?}"
    );
}

/// A dialog the CLI asked the orchestrator to decide waits on that agent, not
/// on the user: the dock, its `1 of N` label and the stage cards leave it out,
/// and the header alone says one is pending. Once the daemon escalates it, the
/// queue takes it over and only then does anything else count it.
#[test]
fn the_drawn_header_counts_a_dialog_the_user_cannot_answer_yet() {
    let theme = Theme::from_env();
    let (width, height) = (140, 40);
    let drawn = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let row = |y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        };
        let dock = (app.direction_area.y..height)
            .map(row)
            .collect::<Vec<_>>()
            .join("\n");
        (row(2), dock)
    };
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "Task t1".into(),
        status: "reviewing".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..view::TaskRow::default()
    }];
    app.view
        .apply(&an_approval_the_cli_asked_the_orchestrator(4, "held"));
    let units = work_units::WorkUnits::new(&app.view);
    let owed = units
        .for_stage("reviewer:t1")
        .expect("the reviewer's stage")
        .decisions(&app.view);
    assert_eq!(
        owed, 0,
        "a card counted a decision its user was never asked about"
    );
    assert!(
        app.decision_queue().is_empty(),
        "a dialog still with the orchestrator queued itself in front of the user"
    );
    assert_eq!(
        app.route_head_keys(key_press(KeyCode::Enter)),
        None,
        "a dialog the user cannot answer took Enter from the composer"
    );
    assert_eq!(
        app.decisions_waiting(),
        1,
        "a pending dialog left the header count"
    );
    let (header, dock) = drawn(&mut app);
    assert!(
        header.contains(&theme.chrome("1 decision(s) waiting")),
        "the drawn header hid a pending dialog: {header:?}"
    );
    assert!(
        !dock.contains(&theme.chrome("1 of 1")),
        "the dock drew a card for a decision it cannot show: {dock:?}"
    );
    // An escalation hands the same dialog to the user. The queue and the card
    // gain it, and the header still counts one item rather than two.
    app.view.apply(&serde_json::json!({
        "seq": 6,
        "kind": "approval_escalated",
        "payload": {"request": "held"}
    }));
    assert_eq!(app.decision_queue().len(), 1);
    assert_eq!(
        app.decisions_waiting(),
        1,
        "the escalation was counted by the header and by the queue"
    );
    let escalated = work_units::WorkUnits::new(&app.view);
    assert_eq!(
        escalated
            .for_stage("reviewer:t1")
            .expect("the reviewer's stage")
            .decisions(&app.view),
        1,
        "the card still hid a decision now put to the user"
    );
    // The dock counts the two user-owned dialogs. The header also counts
    // the dialog still held by the orchestrator.
    app.view
        .apply(&an_approval_the_user_must_answer(8, "second"));
    app.view
        .apply(&an_approval_the_cli_asked_the_orchestrator(9, "still-held"));
    assert_eq!(app.decision_queue().len(), 2);
    assert_eq!(app.decisions_waiting(), 3);
    let (header, dock) = drawn(&mut app);
    assert!(
        header.contains(&theme.chrome("3 decision(s) waiting")),
        "the header omitted a waiting dialog: {header:?}"
    );
    assert!(
        dock.contains(&theme.chrome("1 of 2")),
        "the dock counted dialogs outside its queue: {dock:?}"
    );
    app.view.approvals.clear();
    let (header, dock) = drawn(&mut app);
    assert!(
        !header.contains(&theme.chrome("decision(s) waiting")),
        "the header still counted decisions that resolved"
    );
    assert!(!dock.contains(&theme.chrome("1 of 2")), "{dock:?}");
}

/// The queue is drawn where it is, and arriving changes nothing about the
/// surface the user is working on: it cannot pull focus or take the keyboard
/// from a surface that was not asked to give it up.
#[test]
fn a_decision_arriving_leaves_the_surface_focus_alone() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    let before = app.navigation.clone();
    app.view
        .apply(&an_approval_the_user_must_answer(7, "first"));
    assert_eq!(
        (
            app.navigation.background_focus,
            app.navigation.screen,
            app.navigation.target.clone()
        ),
        (
            before.background_focus,
            before.screen,
            before.target.clone()
        ),
        "a queued decision moved the surface focus"
    );
    assert_eq!(
        app.navigation, before,
        "a queued decision took the keyboard"
    );
    assert_eq!(
        app.decision_queue().len(),
        1,
        "the dialog never reached the queue the dock draws"
    );
    // The same event through the live update path, which is the one that runs
    // while the user is somewhere else in the app.
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![an_approval_the_user_must_answer(9, "second")],
        idle: false,
        observer: false,
    });
    assert_eq!(
        app.navigation, before,
        "an arriving decision changed the navigation state"
    );
    assert_eq!(app.decision_queue().len(), 2);
}

/// The graph footer names `v` as the diff key, so `v` has to be the key the
/// graph answers with one.
#[test]
fn the_graph_key_its_footer_names_for_a_diff_opens_it() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "Task t1".into(),
        status: "approved".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..view::TaskRow::default()
    }];
    app.selected = "worker:t1".into();
    let hint = view::main_footer_hint(view::PanelFocus::Graph, false, false, None, 120);
    assert!(
        hint.contains("v diff") && !hint.contains("d diff"),
        "the graph footer named a key it does not answer: {hint}"
    );
    app.key(key_press(KeyCode::Char('v')));
    assert!(
        app.diff.is_some(),
        "the key the graph footer names for a diff opened nothing"
    );
}

/// The inspector's example is one of the decisions its own line counts, so it
/// quotes a dialog the user of that card owes and never one the orchestrator
/// was asked to decide.
#[test]
fn the_inspector_examples_a_decision_the_user_owes() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    app.graph_inspector_visible = true;
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        title: "Task t1".into(),
        status: "reviewing".into(),
        change_kind: crate::lean::tasks::ChangeKind::Code,
        ..view::TaskRow::default()
    }];
    // The dialog the user does not owe is listed first, which is where a find
    // without the queue's filter would land.
    app.view.approvals.push(view::PendingApproval {
        request: "held".into(),
        seq: 3,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "The orchestrator was asked this".into(),
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
        orchestrator: true,
    });
    app.view.approvals.push(view::PendingApproval {
        request: "mine".into(),
        seq: 5,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "This card asks you".into(),
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
        orchestrator: false,
    });
    app.selected = "worker:t1".into();
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let drawn: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        drawn.contains("This card asks you"),
        "the screen named no decision while counting one: {drawn:?}"
    );
    assert!(
        drawn.contains("1 pending decision(s)"),
        "the line beside the example did not count the one decision the user owes: {drawn:?}"
    );
    assert!(
        !drawn.contains("The orchestrator was asked"),
        "a surface quoted a dialog as the user's while its own count excluded it: {drawn:?}"
    );
}

/// A CLI dialog the daemon asked the orchestrator to decide: not answerable
/// from this frontend until an escalation makes it the user's.
fn an_approval_the_cli_asked_the_orchestrator(seq: u64, request: &str) -> serde_json::Value {
    an_approval(seq, request, "orchestrator")
}

/// A CLI dialog this user has to answer, so it heads the dock queue as it is.
fn an_approval_the_user_must_answer(seq: u64, request: &str) -> serde_json::Value {
    an_approval(seq, request, "user")
}

fn an_approval(seq: u64, request: &str, decider: &str) -> serde_json::Value {
    serde_json::json!({
        "seq": seq,
        "kind": "approval_requested",
        "payload": {
            "request": request,
            "role": "reviewer:t1",
            "provider": "codex",
            "summary": format!("Run the check for {request}?"),
            "decider": decider,
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow_once"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }
    })
}

#[test]
fn footer_clicks_use_rendered_hit_areas_after_unicode_project_names() {
    let mut app = test_app();
    app.view.approvals.push(view::PendingApproval {
        request: "r1".into(),
        seq: 5,
        role: ORCHESTRATOR.into(),
        provider: "codex".into(),
        summary: "Allow command?".into(),
        orchestrator: false,
        options: vec![("1".into(), "Allow".into(), "allow".into())],
    });
    app.project = "Zażółć 👩‍💻 é".into();
    for (width, height) in [(80, 24), (180, 50)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        // The canvas holds the keys, which is the surface that footer belongs
        // to: `h` opens the plan list there, and it is a key the removed
        // decision binding used to share the row with.
        app.set_focus(Focus::Graph);
        let hit = app
            .chrome_keys
            .iter()
            .find(|(_, code, _)| *code == KeyCode::Char('h'))
            .unwrap()
            .0;
        assert_eq!(hit.y, height - 1 - u16::from(height >= 30));
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(
            app.plan_history.is_some(),
            "the footer row hit no action at {width}x{height}"
        );
        app.key(key_press(KeyCode::Esc));
        assert!(
            app.plan_history.is_none(),
            "the row opened a surface that stayed"
        );
    }
}

#[test]
fn direction_bar_buttons_and_keybar_are_clickable_and_modal_safe() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("Retained 👩‍💻 é draft");
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let direction = app.composer_opener.unwrap();
    let click = |area: Rect| event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 1,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    app.mouse(click(direction));
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let (_, cancel) = app.direction_actions.unwrap();
    app.mouse(click(cancel));
    assert_eq!(app.input.text, "Retained 👩‍💻 é draft");
    assert_eq!(app.navigation.screen, Screen::Graph);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let actions = app
        .chrome_keys
        .iter()
        .find(|(_, code, _)| *code == KeyCode::Char(':'))
        .unwrap()
        .0;
    app.mouse(click(actions));
    assert!(app.picker.is_some());
    assert_eq!(app.input.text, "Retained 👩‍💻 é draft");
}

#[test]
fn copy_shortcut_queues_text_for_the_rendering_thread() {
    let mut app = test_app();
    let area = Rect::new(0, 0, 8, 1);
    let mut buffer = ratatui::buffer::Buffer::empty(area);
    buffer.set_string(0, 0, "safe", Style::default());
    app.text_selection
        .draw_scrolled(&mut buffer, Some(area), app.selection_context(), 0);
    for (kind, column) in [
        (MouseEventKind::Down(MouseButton::Left), 0),
        (MouseEventKind::Drag(MouseButton::Left), 3),
    ] {
        app.text_selection.mouse(event::MouseEvent {
            kind,
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    }
    assert!(app.key(key_press(KeyCode::Char('y'))));
    let text = app
        .pending_clipboard
        .take()
        .expect("key queues text, never writes stdout");
    assert_eq!(text, "safe");
    let mut output = Vec::new();
    assert_eq!(
        clipboard::copy_text(&mut output, &text).unwrap(),
        clipboard::CopyMethod::Osc52
    );
    assert_eq!(output, b"\x1b]52;c;c2FmZQ==\x07");
    assert!(app.pending_clipboard.is_none());
}

#[test]
fn the_wheel_scrolls_the_graph_it_is_over_and_the_view_stays_where_the_user_left_it() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = test_app();
    app.view.tasks = (0..12)
        .map(|n| view::TaskRow {
            id: format!("t{n}"),
            title: format!("Task {n}"),
            status: "working".into(),
            ..view::TaskRow::default()
        })
        .collect();
    app.view.layout_revision += 1;
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = app.graph_area.expect("graph drawn beside the chat");
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    for _ in 0..3 {
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: area.x + 1,
            row: area.y + 1,
            modifiers: KeyModifiers::NONE,
        });
    }
    let scrolled = app.offset.1;
    assert!(scrolled > 0, "the wheel over the graph pans it");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(
        app.offset.1, scrolled,
        "the selection does not pull it back"
    );
    assert_eq!(
        app.navigation.background_focus,
        Focus::Graph,
        "scrolling moves no focus"
    );
}

#[test]
fn a_wrapped_list_item_continues_under_its_text() {
    use super::theme::wrap;
    assert_eq!(
        wrap("  - [high] audit and review are missing or stale", 24),
        [
            "  - [high] audit and ",
            "    review are missing ",
            "    or stale"
        ]
    );
    assert_eq!(
        wrap("12. first step done", 12),
        ["12. first ", "    step ", "    done"]
    );
    assert_eq!(wrap("-dash not a list", 8), ["-dash ", "not a ", "list"]);
}

#[test]
fn the_inspector_has_a_shortcut_a_terminal_does_not_send_as_tab() {
    let mut app = App::test_app();
    app.key(key_press(KeyCode::Char('w')));
    let details = app.details.as_ref().expect("w opens the inspector");
    assert_eq!(details.key, "conversation");
}

#[test]
fn a_hint_drops_its_least_needed_parts_and_keeps_its_way_out() {
    use super::view::fit_hint;
    let parts = ["↑/↓ card", "Enter fold", "e all", "Esc back"];
    assert_eq!(
        fit_hint(&parts, 80, true),
        "↑/↓ card · Enter fold · e all · Esc back"
    );
    assert_eq!(
        fit_hint(&parts, 33, true),
        "↑/↓ card · Enter fold · Esc back"
    );
    assert_eq!(fit_hint(&parts, 5, true), "↑/↓ card · Esc back");
    assert_eq!(fit_hint(&parts[..3], 22, false), "↑/↓ card · Enter fold");
}

#[test]
fn take_control_waits_for_the_daemon_to_confirm_the_lease_change() {
    let mut app = test_app();
    let follow = |app: &mut App, observer| {
        app.apply_update(Update::Events {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            events: Vec::new(),
            idle: true,
            observer,
        })
    };
    follow(&mut app, true);
    assert!(app.observer);
    app.run_workflow(Command::TakeControl);
    assert!(
        app.observer,
        "a request is not confirmation of a lease change"
    );
    follow(&mut app, false);
    assert!(!app.observer);
}

#[test]
fn project_poll_cannot_resurrect_a_session_while_delete_is_settling() {
    let mut app = test_app();
    let path = std::path::PathBuf::from("/tmp/project-a");
    let daemon = app.daemon_key();
    let deleted = app.conversation_key("deleted-id");
    app.deleted_conversations
        .insert(deleted.clone(), path.clone());

    app.apply_update(Update::ProjectStatus {
        daemon: daemon.clone(),
        path: path.clone(),
        conversations: vec![serde_json::json!({"id":"deleted-id"})],
    });
    assert!(app.deleted_conversations.contains_key(&deleted));

    app.apply_update(Update::ProjectStatus {
        daemon,
        path,
        conversations: Vec::new(),
    });
    assert!(!app.deleted_conversations.contains_key(&deleted));
}

#[test]
fn late_document_fetches_cannot_replace_selection_or_discard_a_draft() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("Keep my draft 👩‍💻");
    let mut details = Details::new("orchestrator".into());
    details.load_task(serde_json::json!({"_result_documents":[{"id":"new","path":"new.md"}]}));
    details.switch_tab(details::CONVERSATION);
    details.query = "café".into();
    details.selected_result_document = Some("result_document:new".into());
    details.result_selection_generation = 2;
    app.details = Some(details);
    for (conversation, generation, selection, id) in [
        (
            app.conversation_key("other"),
            app.generation,
            2,
            "result_document:new",
        ),
        (
            app.active_conversation_key(),
            app.generation + 1,
            2,
            "result_document:new",
        ),
        (
            app.active_conversation_key(),
            app.generation,
            1,
            "result_document:old",
        ),
    ] {
        app.apply_update_inner(Update::ResultDocument {
            conversation,
            generation,
            key: "orchestrator".into(),
            selection,
            id: id.into(),
            result: Err("late error".into()),
        });
        assert!(app.details.as_ref().unwrap().result_error.is_none());
    }
    app.apply_update_inner(Update::ResultDocument {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        key: "orchestrator".into(),
        selection: 2,
        id: "result_document:new".into(),
        result: Err("content file was removed".into()),
    });
    let details = app.details.as_ref().unwrap();
    assert_eq!(
        details.result_error.as_ref().unwrap().1,
        "content file was removed"
    );
    assert_eq!(details.query, "café");
    assert_eq!(app.input.text, "Keep my draft 👩‍💻");
}

#[test]
fn grouped_selection_restores_a_stage_and_keeps_each_workbench_document_and_query() {
    let mut app = test_app();
    let state = tempfile::tempdir().unwrap();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        round: 2,
        reviewer_summary: Some("Review".into()),
        ..Default::default()
    }];
    app.view.agents.insert(
        "reviewer:t1".into(),
        view::Agent {
            running: true,
            ..Default::default()
        },
    );
    app.select_node("worker:t1".into());
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.details.as_ref().unwrap().key, "reviewer:t1");
    app.navigation.update_presentation(|presentation| {
        presentation.tab = WorkbenchTab::Summary;
        presentation.terminal_percent = 65;
    });
    let reviewer = app.details.as_mut().unwrap();
    reviewer.prepare_workbench_details(None, WorkbenchTab::Summary);
    reviewer.query = "review query é".into();
    reviewer.scroll = 17;
    reviewer.selected_result_document = Some("result".into());
    reviewer
        .documents
        .insert("result".into(), result_for_test(state.path()));
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().query = "worker query 👩‍💻".into();
    app.details.as_mut().unwrap().scroll = 5;
    app.open_details("reviewer:t1".into());
    let reviewer = app.details.as_ref().unwrap();
    assert_eq!(reviewer.query, "review query é");
    assert_eq!(reviewer.scroll, 17);
    assert_eq!(reviewer.selected_result_document.as_deref(), Some("result"));
    assert!(reviewer.documents.contains_key("result"));
    assert_eq!(app.navigation.presentation().terminal_percent, 65);
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.screen, Screen::Graph);
    app.select_node("worker:t1".into());
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.details.as_ref().unwrap().key, "reviewer:t1");
    app.open_details("worker:t1".into());
    assert_eq!(app.details.as_ref().unwrap().query, "worker query 👩‍💻");
    assert_eq!(app.details.as_ref().unwrap().scroll, 5);
}

#[test]
fn session_send_opens_conversation_only_if_navigation_has_not_moved() {
    use std::os::unix::net::UnixListener;
    for navigation in ["none", "keyboard", "mouse"] {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
        let (accepted_tx, accepted_rx) = std::sync::mpsc::channel();
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let request: serde_json::Value = crate::transport::read(&mut reader).unwrap().unwrap();
            assert_eq!(request["request"]["op"], "send");
            accepted_tx.send(()).unwrap();
            reply_rx.recv().unwrap();
            crate::transport::write(
                reader.get_mut(),
                &serde_json::json!({"data":{},"error":null}),
            )
            .unwrap();
        });
        let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            title: "Selected task".into(),
            ..Default::default()
        });
        app.key(key_press(KeyCode::Char('i')));
        app.paste("Keep the branch 👩‍💻 é");
        app.key(key_press(KeyCode::Enter));
        accepted_rx.recv_timeout(Duration::from_secs(120)).unwrap();
        if navigation != "none" {
            app.key(key_press(KeyCode::Esc));
            if navigation == "keyboard" {
                app.key(key_press(KeyCode::Char('w')));
                assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
            } else {
                let mut terminal =
                    ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 50)).unwrap();
                terminal.draw(|frame| app.draw(frame)).unwrap();
                let graph = app.graph_for_key();
                let node = graph.node("worker:t1").unwrap();
                let area = app.graph_area.unwrap();
                app.mouse(event::MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: area.x + node.x + 2 - app.offset.0,
                    row: area.y + node.y + 2 - app.offset.1,
                    modifiers: KeyModifiers::NONE,
                });
                assert_eq!(app.selected, "worker:t1");
            }
        }
        reply_tx.send(()).unwrap();
        app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
        assert_eq!(
            app.navigation.presentation().tab,
            if navigation != "none" {
                WorkbenchTab::Summary
            } else {
                WorkbenchTab::Conversation
            }
        );
        if navigation == "mouse" {
            assert_eq!(app.navigation.screen, Screen::Graph);
            assert!(app.details.is_none());
        }
        assert!(!app.sending);
        assert!(app.input.is_empty());
        server.join().unwrap();
    }
}

#[test]
fn canvas_and_stage_composers_own_their_keys_and_preserve_independent_drafts() {
    let mut app = test_app();
    app.view.tasks = vec![view::TaskRow {
        id: "t1".into(),
        uuid: Some("uuid-1".into()),
        reviewer_summary: Some("Review".into()),
        ..Default::default()
    }];
    app.key(key_press(KeyCode::Char('i')));
    app.paste("Session 👩‍💻 é");
    app.key(key_ctrl('j'));
    // `d` is chat text here. It used to name a decision surface that could
    // open over this composer; the queue head took that job, and the head only
    // holds the chat keys, never the keys of a composer that is already open.
    app.key(key_press(KeyCode::Char('d')));
    assert_eq!(app.input.text, "Session 👩‍💻 é\nd");
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Composer);
    app.key(key_press(KeyCode::Esc));
    app.open_details("reviewer:t1".into());
    app.key(key_press(KeyCode::Char('i')));
    app.paste("Review draft");
    app.key(key_ctrl('j'));
    app.key(key_press(KeyCode::Char('h')));
    assert!(app.plan_history.is_none());
    let key = app.details.as_ref().unwrap().composer_key();
    assert_eq!(
        app.agent_drafts.borrow()[&key].input.text,
        "Review draft\nh"
    );
    app.key(key_press(KeyCode::Esc));
    app.open_details("worker:t1".into());
    app.key(key_press(KeyCode::Char('i')));
    app.paste("Worker draft");
    app.key(key_press(KeyCode::Esc));
    app.open_details("reviewer:t1".into());
    assert_eq!(
        app.agent_drafts.borrow()[&key].input.text,
        "Review draft\nh"
    );
    assert_eq!(app.input.text, "Session 👩‍💻 é\nd");
}

#[test]
fn modal_input_help_precedes_background_composer_buttons() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("unsent 👩‍💻 é");
    let focus = app.navigation.clone();
    let send = Rect::new(1, 1, 6, 1);
    let cancel = Rect::new(8, 1, 8, 1);
    app.direction_actions = Some((send, cancel));
    app.show_help(Help::Chat);
    for area in [send, cancel] {
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.help.is_some());
        assert_eq!(app.navigation, focus);
        assert_eq!(app.input.text, "unsent 👩‍💻 é");
    }
    app.paste("must not reach composer");
    app.key(key_press(KeyCode::Char('x')));
    assert_eq!(app.input.text, "unsent 👩‍💻 é");
    app.key(key_press(KeyCode::Esc));
    assert!(app.help.is_none());
    assert_eq!(app.navigation, focus);
    app.paste(" continued");
    assert_eq!(app.input.text, "unsent 👩‍💻 é continued");
}

#[test]
fn modal_input_flow_blocks_paste_and_background_pointer_navigation() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("draft");
    app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t1"));
    let title = app.flow_editor.as_ref().unwrap().title_input.text.clone();
    let navigation = app.navigation.clone();
    let scroll = app.scroll;
    app.paste("not a chat message");
    for kind in [
        MouseEventKind::ScrollUp,
        MouseEventKind::ScrollDown,
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Drag(MouseButton::Left),
    ] {
        app.mouse(event::MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    }
    assert_eq!(app.input.text, "draft");
    assert_eq!(app.scroll, scroll);
    assert_eq!(app.navigation, navigation);
    assert_eq!(app.flow_editor.as_ref().unwrap().title_input.text, title);
    assert!(app.native_input_blocked());
    app.key(key_press(KeyCode::Esc));
    assert!(app.flow_editor.is_none());
    assert_eq!(app.input.text, "draft");
}

#[test]
fn modal_input_help_picker_and_comment_editor_have_one_owner() {
    let mut app = test_app();
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "comment:test".into(),
        input: InputBuffer::with_text("comment"),
    });
    app.picker = Some(Picker::new(Kind::Commands));
    app.picker.as_mut().unwrap().query = "query".into();
    app.show_help(Help::Chat);
    app.paste(" ignored");
    app.key(key_press(KeyCode::Char('x')));
    assert_eq!(app.picker.as_ref().unwrap().query, "query");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "comment");
    app.key(key_press(KeyCode::Esc));
    app.paste(" picker");
    assert_eq!(app.picker.as_ref().unwrap().query, "querypicker");
    app.key(key_press(KeyCode::Esc));
    app.paste(" editor");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "comment editor");
    app.key(key_press(KeyCode::Esc));
    assert!(app.editor.is_none());
    assert_eq!(app.get_comment_draft("comment:test").text, "comment editor");
}

#[test]
fn modal_input_restores_native_key_paste_and_mouse_after_help() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("session draft");
    app.open_details("worker:t1".into());
    app.key(key_press(KeyCode::Tab));
    let received = app.bind_native_input_for_test();
    app.key(key_press(KeyCode::Char('t')));
    assert!(app.native_focused());
    let navigation = app.navigation.clone();
    app.show_help(Help::Details);
    app.key(key_press(KeyCode::Char('x')));
    app.paste("hidden paste");
    let mouse = event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 2,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };
    app.mouse(mouse);
    assert!(received.try_recv().is_err());
    assert_eq!(app.navigation, navigation);
    app.key(key_press(KeyCode::Esc));
    assert!(app.native_focused());
    let key = key_press(KeyCode::Char('x'));
    app.key(key);
    assert!(
        matches!(received.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Key { event })) if event == key)
    );
    app.paste("native paste");
    assert!(
        matches!(received.try_recv(), Ok(native_view::Command::Input(crate::lean::terminal::Input::Paste { text })) if text == "native paste")
    );
    app.mouse(mouse);
    assert!(matches!(
        received.try_recv(),
        Ok(native_view::Command::Input(
            crate::lean::terminal::Input::Mouse { .. }
        ))
    ));
    assert_eq!(app.input.text, "session draft");
}

#[test]
fn modal_input_help_is_visible_over_flow_and_configuration() {
    for configuration in [false, true] {
        let mut app = test_app();
        if configuration {
            app.config_editor = Some(
                config::ConfigEditor::new(
                    include_str!("../../../examples/antislop.toml"),
                    "project.toml".into(),
                )
                .unwrap(),
            );
        } else {
            app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t1"));
        }
        app.show_help(Help::Chat);
        assert!(app.help.is_some());
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(
            terminal_text(&terminal).contains("help ·"),
            "configuration={configuration}"
        );
        app.key(key_press(KeyCode::Esc));
        assert!(app.help.is_none());
        assert_eq!(app.config_editor.is_some(), configuration);
        assert_eq!(app.flow_editor.is_some(), !configuration);
    }
}

#[test]
fn modal_input_filter_and_recovery_isolate_search_and_drafts() {
    for layer in 0..3 {
        let mut app = test_app();
        app.open_details("worker:t1".into());
        app.details.as_mut().unwrap().searching = true;
        app.details.as_mut().unwrap().query = "saved query".into();
        app.input = InputBuffer::with_text("saved draft");
        match layer {
            0 => app.graph_filters = Some(Default::default()),
            1 => app.open_agent_menu(),
            _ => app.unblock = Some(unblock::Unblock::orchestrator()),
        }
        let navigation = app.navigation.clone();
        app.paste("ignored");
        app.key(key_ctrl('o'));
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.navigation, navigation);
        assert_eq!(app.details.as_ref().unwrap().query, "saved query");
        assert_eq!(app.input.text, "saved draft");
        assert!(app.native_input_blocked());
        app.key(key_press(KeyCode::Esc));
        assert!(app.graph_filters.is_none() && app.agent_menu.is_none());
        assert!(app.unblock.is_none());
        assert!(app.details.as_ref().unwrap().searching);
    }
}

/// A waiting decision is the head of the queue, not a layer over the app: it
/// takes the chat surface's keys and owns nothing else. The surface that used
/// to sit here as its own modal owner is gone, so this is the assertion that
/// keeps it from coming back — a CLI attached to the Workbench still receives
/// its keys, and a surface the user opened keeps its own.
#[test]
fn a_waiting_decision_owns_the_chat_keys_and_blocks_nothing_else() {
    let approval = || view::PendingApproval {
        request: "permission".into(),
        seq: 6,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "Allow?".into(),
        orchestrator: false,
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
    };
    // Nothing but the decision waits: no surface is blocked, and the keys a
    // user types still go to the draft.
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.input = InputBuffer::with_text("saved draft");
    app.view.approvals.push(approval());
    assert_eq!(app.decision_queue().len(), 1);
    assert_eq!(
        app.input_owner(InputKind::Key),
        InputOwner::Navigation,
        "a queued decision became an owner over the app instead of the head of its queue"
    );
    assert!(
        !app.native_input_blocked(),
        "a waiting decision blocked the native CLI it never draws over"
    );
    app.paste(" appended");
    assert_eq!(app.input.text, "saved draft appended");
    // A search the user opened keeps its keys with the decision queued behind
    // it: what is typed belongs to the search, not to the draft behind it.
    app.set_focus(Focus::Graph);
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().searching = true;
    app.details.as_mut().unwrap().query = "saved query".into();
    app.view.approvals.push(approval());
    assert_eq!(app.decision_queue().len(), 2);
    assert_eq!(
        app.input_owner(InputKind::Key),
        InputOwner::DetailsInput,
        "a queued decision took the keys away from the search that was open"
    );
    assert!(
        app.native_input_blocked(),
        "the search that used to block the native CLI stopped blocking it"
    );
    app.paste(" typed");
    assert_eq!(
        app.input.text, "saved draft appended",
        "the queued decision pulled the paste out of the search and into the draft"
    );
}

/// The configuration editor covers every row it needs, like the flow and
/// comment editors, so a queued decision must stay indicated on the frame's
/// last row while it is open — and its Enter answers nothing.
#[test]
fn the_queue_is_indicated_while_the_configuration_editor_owns_the_frame() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let mut app = test_app();
        app.config_editor = Some(
            config::ConfigEditor::new(
                include_str!("../../../examples/antislop.toml"),
                "project.toml".into(),
            )
            .unwrap(),
        );
        app.view.approvals.push(view::PendingApproval {
            request: "permission".into(),
            seq: 6,
            role: "worker:t1".into(),
            provider: "codex".into(),
            summary: "Allow?".into(),
            orchestrator: false,
            options: vec![("allow".into(), "Allow".into(), "allow".into())],
        });
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let head = theme.chrome("orchestrator question · 1 of 1 · Allow");
        assert!(
            terminal_text(&terminal).contains(&head),
            "the queued head has to show while the configuration editor is open: color={color} ascii={ascii}"
        );
        app.key(key_press(KeyCode::Enter));
        assert!(
            app.config_editor
                .as_ref()
                .is_some_and(|editor| editor.visible),
            "the editor's Enter left the configuration editor"
        );
        assert_eq!(
            app.submission(&decision_queue::QueueId::Approval("permission".into())),
            decision_queue::Submit::Idle,
            "the editor's Enter answered the approval"
        );
    }
}

/// The recovery consent modal stops above the dock, so the queue's head line
/// stays visible while integration waits for consent.
#[test]
fn the_queue_stays_indicated_while_the_recovery_consent_modal_is_open() {
    let mut app = test_app();
    app.view.approvals.push(view::PendingApproval {
        request: "permission".into(),
        seq: 6,
        role: "worker:t1".into(),
        provider: "codex".into(),
        summary: "Allow?".into(),
        orchestrator: false,
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
    });
    app.recovery_consent = Some(consent::RecoveryConsent {
        plan: "p1".into(),
        task: "t1".into(),
        status: "needs_user".into(),
        target: "project working tree".into(),
        base: "base123456".into(),
        result: "result123456".into(),
        token: "token".into(),
        require_all: false,
        files: vec![("src/a.rs".into(), false)],
        selected: 0,
        scroll: 0,
        confirming: false,
        error: None,
    });
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen = terminal_text(&terminal);
    assert!(
        screen.contains("Recovery integration consent"),
        "the consent modal did not paint: {screen:?}"
    );
    let head = Theme::from_env().chrome("orchestrator question · 1 of 1 · Allow");
    assert!(
        screen.contains(&head),
        "the consent modal covered the queue's head line: {screen:?}"
    );
}

/// The keys that used to open that surface are free now: they reach the chat
/// surface they were always competing with, and no overlay opens.
#[test]
fn the_keys_that_replaced_the_decision_layer_reach_the_chat_surface() {
    for code in [KeyCode::F(2), KeyCode::Char('d')] {
        let mut app = test_app();
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        app.input = InputBuffer::with_text("draft");
        app.view.approvals.push(view::PendingApproval {
            request: "permission".into(),
            seq: 6,
            role: "worker:t1".into(),
            provider: "codex".into(),
            summary: "Allow?".into(),
            orchestrator: false,
            options: vec![("allow".into(), "Allow".into(), "allow".into())],
        });
        // The decision waits, and the head claims only what it answers with.
        assert_eq!(app.decision_queue().len(), 1);
        assert_eq!(app.input.text, "draft", "a queued head cleared the draft");
        app.key(key_press(code));
        assert!(app.picker.is_none(), "{code} opened a picker");
        assert!(app.help.is_none(), "{code} opened help");
        assert!(
            !app.view.paused,
            "{code} reached a workflow action behind the head"
        );
    }
}

#[test]
fn modal_input_image_drop_belongs_to_picker_or_comment_editor() {
    for picker in [false, true] {
        let mut app = test_app();
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        app.input = InputBuffer::with_text("chat draft");
        app.editor = Some(Editor {
            diff_anchor: None,
            target: "comment:test".into(),
            input: InputBuffer::with_text("comment"),
        });
        if picker {
            app.picker = Some(Picker::new(Kind::Commands));
        }
        app.paste("file:///missing-modal-image.png");
        assert_eq!(app.input.text, "chat draft");
        assert!(app.image_drafts.is_empty());
        assert!(app.notice.is_none());
        if picker {
            assert_eq!(
                app.picker.as_ref().unwrap().query,
                "file:///missing-modal-image.png"
            );
            assert_eq!(app.editor.as_ref().unwrap().input.text, "comment");
        } else {
            assert_eq!(
                app.editor.as_ref().unwrap().input.text,
                "commentfile:///missing-modal-image.png"
            );
        }
    }
}

#[test]
fn modal_input_preserves_event_specific_form_and_composer_exceptions() {
    let mut app = test_app();
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((
        42,
        serde_json::from_value(
            serde_json::json!({"id":"scope", "context":"Scope", "question":"Which scope?", "options":[]}),
        )
        .unwrap(),
    ));
    app.sync_interview();
    let active = app.active_conversation_key();
    app.interview_forms.get_mut(&active).unwrap().visible = true;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "comment:test".into(),
        input: InputBuffer::with_text("comment"),
    });
    app.key(key_press(KeyCode::Char('x')));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "commentx");
    app.interview_forms
        .get_mut(&app.active_conversation_key())
        .unwrap()
        .summon();
    app.key(key_press(KeyCode::Char('x')));
    app.paste(" paste");
    assert_eq!(app.interview_forms[&active].input.text, "x");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "commentx paste");

    let mut app = test_app();
    app.open_details("conversation".into());
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.details.as_mut().unwrap().searching = true;
    app.details.as_mut().unwrap().query = "kept search".into();
    app.paste("session paste");
    assert_eq!(app.input.text, "session paste");
    assert_eq!(app.details.as_ref().unwrap().query, "kept search");
}

#[test]
fn sidebar_projection_builds_on_actual_draw() {
    for size in [40, 80, 160, 320] {
        let mut app = test_app();
        app.view.tasks = (0..size)
            .map(|n| view::TaskRow {
                id: format!("t{n}"),
                title: format!("Task {n}"),
                reviewer_summary: Some("Reviewed".into()),
                ..Default::default()
            })
            .collect();
        app.open_details(format!("reviewer:t{}", size - 1));
        let mut terminal = Terminal::new(TestBackend::new(140, 24)).unwrap();
        workbench::PROJECTION_BUILDS.with(|count| count.set((0, 0)));
        workbench::METADATA_WORK.with(|count| count.set((0, 0)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        eprintln!(
            "metadata size={size} work={:?}",
            workbench::METADATA_WORK.with(|count| count.get())
        );
        assert_eq!(
            workbench::METADATA_WORK.with(|count| count.get()),
            (size, size)
        );
        let builds = workbench::PROJECTION_BUILDS.with(|count| count.get());
        eprintln!(
            "actual App::draw visible sidebar: WorkUnits={} rows={}",
            builds.0, builds.1
        );
        assert_eq!(builds, (1, 1));
        assert!(app.workbench_areas.list_visible);
        app.view.tasks[size - 1].title = "Updated".into();
        workbench::PROJECTION_BUILDS.with(|count| count.set((0, 0)));
        workbench::METADATA_WORK.with(|count| count.set((0, 0)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        eprintln!(
            "metadata size={size} work={:?}",
            workbench::METADATA_WORK.with(|count| count.get())
        );
        assert_eq!(
            workbench::METADATA_WORK.with(|count| count.get()),
            (size, size)
        );
        let builds = workbench::PROJECTION_BUILDS.with(|count| count.get());
        eprintln!(
            "actual App::draw refreshed sidebar: WorkUnits={} rows={}",
            builds.0, builds.1
        );
        assert_eq!(builds, (1, 1));
        app.navigation
            .update_presentation(|presentation| presentation.list_visible = false);
        workbench::PROJECTION_BUILDS.with(|count| count.set((0, 0)));
        workbench::METADATA_WORK.with(|count| count.set((0, 0)));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        eprintln!(
            "metadata size={size} work={:?}",
            workbench::METADATA_WORK.with(|count| count.get())
        );
        assert_eq!(workbench::METADATA_WORK.with(|count| count.get()), (0, 0));
        let builds = workbench::PROJECTION_BUILDS.with(|count| count.get());
        eprintln!(
            "actual App::draw hidden sidebar: WorkUnits={} rows={}",
            builds.0, builds.1
        );
        assert_eq!(builds, (0, 0));
        assert!(!app.workbench_areas.list_visible);
    }
}

#[test]
fn sidebar_metadata_uses_first_match_and_current_view() {
    for size in [0, 1, 40, 80, 160, 320] {
        let mut view = view::View::default();
        view.tasks = (0..size)
            .map(|n| view::TaskRow {
                id: format!("t{n}"),
                ..Default::default()
            })
            .collect();
        let projection = super::work_units::WorkUnits::new(&view);
        view.tasks.truncate(size / 2);
        workbench::METADATA_WORK.with(|count| count.set((0, 0)));
        let rows = workbench::sidebar_with_units(&view, &projection);
        assert_eq!(rows.iter().filter(|row| row.metadata).count(), size / 2);
        assert_eq!(
            workbench::METADATA_WORK.with(|count| count.get()),
            (size / 2, size)
        );
        eprintln!(
            "missing metadata units={size} index_visits={} lookups={size}",
            size / 2
        );
        assert_eq!(rows.iter().filter(|row| row.stage).count(), size + 1);
    }
    let mut view = view::View::default();
    view.tasks = vec![view::TaskRow {
        id: "task".into(),
        kind: "implementation".into(),
        round: 3,
        title: "Title".into(),
        reviewer_summary: Some("Review".into()),
        ..Default::default()
    }];
    let projection = super::work_units::WorkUnits::new(&view);
    view.tasks.push(view::TaskRow {
        id: "task".into(),
        kind: "wrong duplicate".into(),
        round: 99,
        ..Default::default()
    });
    let rows = workbench::sidebar_with_units(&view, &projection);
    let metadata: Vec<_> = rows.iter().filter(|row| row.metadata).collect();
    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata[0].label, "  implementation · round 3");
    view.tasks.reverse();
    let rows = workbench::sidebar_with_units(&view, &projection);
    assert_eq!(
        rows.iter().find(|row| row.metadata).unwrap().label,
        "  wrong duplicate · round 99"
    );
    view.tasks.clear();
    let missing = workbench::sidebar_with_units(&view, &projection);
    assert!(missing.iter().all(|row| !row.metadata));
    assert_eq!(
        missing
            .iter()
            .filter(|row| row.stage)
            .map(|row| &row.key)
            .collect::<Vec<_>>(),
        rows.iter()
            .filter(|row| row.stage)
            .map(|row| &row.key)
            .collect::<Vec<_>>()
    );
}

#[test]
fn sidebar_scroll_click_and_refresh_preserve_stage_order() {
    let mut app = test_app();
    app.view.tasks = (0..20)
        .map(|n| view::TaskRow {
            id: format!("t{n}"),
            title: format!("Task {n}"),
            reviewer_summary: Some("Review".into()),
            ..Default::default()
        })
        .collect();
    app.view.tasks.push(view::TaskRow {
        id: "options".into(),
        kind: "options".into(),
        title: "Options".into(),
        ..Default::default()
    });
    app.view.tasks[19].depends_on.push("options".into());
    app.view
        .task_meta
        .entry("options".into())
        .or_default()
        .options_for = Some("t19".into());
    app.open_details("reviewer:t19".into());
    let rows = workbench::sidebar(&app.view);
    let stages: Vec<_> = rows
        .iter()
        .filter(|r| r.stage)
        .map(|r| r.key.as_str())
        .collect();
    assert_eq!(
        &stages[stages.len() - 3..],
        ["worker:options", "worker:t19", "reviewer:t19"]
    );
    let middle = WorkbenchTarget::Agent("worker:t10".into());
    let start = workbench::visible_start(&rows, &middle, 9);
    let centered = &rows[start + 4];
    assert_eq!(centered.key, "worker:t10");
    assert!(centered.stage, "center the agent row with the matching key");
    let first = WorkbenchTarget::Agent(ORCHESTRATOR.into());
    assert_eq!(workbench::visible_start(&rows, &first, 9), 0);
    let full_height = u16::try_from(rows.len()).unwrap();
    assert_eq!(
        workbench::visible_start(&rows, &app.navigation.target, full_height),
        0
    );
    let mut terminal = Terminal::new(TestBackend::new(140, 12)).unwrap();
    let theme = Theme::new(true, false);
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let area = app.workbench_areas.list;
    let start = rows.len() - usize::from(area.height);
    assert_eq!(
        workbench::visible_start(&rows, &app.navigation.target, area.height),
        start
    );
    let buffer = terminal.backend().buffer();
    for (offset, row) in rows
        .iter()
        .skip(start)
        .take(usize::from(area.height))
        .enumerate()
    {
        let y = area.y + offset as u16;
        let selected = !row.label.is_empty()
            && matches!(
                row.key.as_str(),
                "worker:options" | "worker:t19" | "reviewer:t19"
            );
        let fill = if selected {
            theme.selected()
        } else {
            theme.overlay()
        };
        for x in area.x..area.right() {
            assert_eq!(Some(buffer[(x, y)].bg), fill.bg, "sidebar row {row:?}");
        }
        if row.stage {
            let active = row.key == "reviewer:t19";
            let marker = if active { theme.glyphs().to } else { " " };
            assert_eq!(buffer[(area.x, y)].symbol(), marker, "{row:?}");
            assert_eq!(
                buffer[(area.x + 2, y)].symbol(),
                theme.status_glyph(graph::health(&app.view, &row.key).name())
            );
            if active {
                assert_eq!(Some(buffer[(area.x + 2, y)].fg), theme.accent().fg);
            }
        }
    }
    let (offset, expected) = rows
        .iter()
        .skip(start)
        .take(usize::from(area.height))
        .enumerate()
        .find(|(_, r)| r.key == "worker:t19" && r.stage)
        .unwrap();
    let expected = expected.key.clone();
    workbench::PROJECTION_BUILDS.with(|count| count.set((0, 0)));
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y + offset as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.details.as_ref().unwrap().key, expected);
    assert_eq!(workbench::PROJECTION_BUILDS.with(|count| count.get().1), 1);
    app.view.tasks[19].title = "Changed title".into();
    app.view.tasks[19].round = 7;
    app.view.tasks[19].kind = "research".into();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    assert_eq!(
        terminal.backend().buffer()[(area.x, area.y + offset as u16)].symbol(),
        theme.glyphs().to
    );
    let text = terminal_text(&terminal);
    assert!(text.contains("Changed title"));
    assert!(text.contains("round 7"));
    assert!(text.contains("research"));
    app.view.tasks[19].reviewer_summary = None;
    app.open_details("reviewer:t19".into());
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let rows = workbench::sidebar(&app.view);
    let area = app.workbench_areas.list;
    let start = workbench::visible_start(&rows, &app.navigation.target, area.height);
    let worker = rows[start..]
        .iter()
        .take(usize::from(area.height))
        .position(|row| row.stage && row.key == "worker:t19")
        .expect("the active task is visible before a reviewer appears");
    assert_eq!(
        Some(terminal.backend().buffer()[(area.x, area.y + worker as u16)].bg),
        theme.selected().bg
    );
    app.view = view::View::default();
    app.open_details("orchestrator".into());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!terminal_text(&terminal).contains("Changed title"));
}

#[test]
fn graph_inspector_prioritizes_each_selected_roles_content_and_preserves_actions() {
    use crate::lean::tui::view::{AUDITOR, PLAN_REVIEWER};
    use crate::lean::tui::work_units::InspectorAction;
    for (width, height) in [(160, 40), (160, 24), (80, 24)] {
        let mut app = test_app();
        app.graph_inspector_visible = true;
        app.navigation.compact_secondary = width < 120;
        app.input = InputBuffer::with_text("Unsent 👩‍💻 é draft");
        app.view.plan_doc = "Published plan".into();
        app.view.plan_preview = Some("Proposed migration plan\n".repeat(100));
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            title: "Migration protocol for all existing consumers TITLE-END".into(),
            goal: "Keep persisted data.\nDescribe the rollback.\nCheck empty projects.\nVerify older schemas.\nGOAL-END".into(),
            status: "reviewing".into(),
            integration: Some(serde_json::json!({"detail":"committed as d34db33f"})),
            round: 2,
            effect: Some("Worker migrated the schema".into()),
            effect_cut: Some(true),
            summary: Some("Migration delivered".into()),
            reviewer_summary: Some("Reviewer checked data integrity".into()),
            obligations: Some(serde_json::json!({"total":2,"ok":2,"missing":0})),
            ..Default::default()
        });
        for key in [
            crate::lean::PLANNER,
            PLAN_REVIEWER,
            AUDITOR,
            "worker:t1",
            "reviewer:t1",
        ] {
            app.view.agents.insert(key.into(), view::Agent::default());
        }
        app.view
            .reviews
            .insert(PLAN_REVIEWER.into(), vec!["Plan verdict: approved".into()]);
        app.view
            .reviews
            .insert(AUDITOR.into(), vec!["Audit verdict: complete".into()]);
        for (index, (sender, target, text)) in [
            ("You", ORCHESTRATOR, "Obsolete exchange"),
            (ORCHESTRATOR, "You", "Earlier response"),
            ("You", ORCHESTRATOR, "Current question"),
            ("t1/reviewer", ORCHESTRATOR, "Newest reply 👩‍💻 é"),
            ("t1", "planner", "Unrelated private mail"),
        ]
        .into_iter()
        .enumerate()
        {
            app.view.messages.push(view::MessageEntry {
                id: index.to_string(),
                sent_at: None,
                sender: sender.into(),
                target: target.into(),
                text: text.into(),
                state: "delivered".into(),
                kind: "agent".into(),
            });
        }
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        for (key, heading, text) in [
            (ORCHESTRATOR, "Recent messages", "Newest reply"),
            (
                crate::lean::PLANNER,
                "Latest submitted plan",
                "Proposed migration plan",
            ),
            (PLAN_REVIEWER, "Latest review", "Plan verdict: approved"),
            (AUDITOR, "Latest review", "Audit verdict: complete"),
            ("worker:t1", "Goal", "Keep persisted data"),
            ("reviewer:t1", "Goal", "Keep persisted data"),
        ] {
            app.select_work_stage(key.into());
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let (hit, _) = app
                .inspector_hits
                .iter()
                .find(|(_, action)| matches!(action, InspectorAction::Pty(role) if role == key))
                .expect("the selected stage has its own PTY action");
            let buffer = terminal.backend().buffer();
            let inspector = buffer
                .content
                .chunks(usize::from(width))
                .take(usize::from(app.direction_area.y))
                .map(|row| {
                    row[usize::from(hit.x)..usize::from(hit.right())]
                        .iter()
                        .map(|cell| cell.symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                inspector.contains(heading),
                "{key} {width}x{height}: {inspector}"
            );
            assert!(
                inspector.contains(text),
                "{key} {width}x{height}: {inspector}"
            );
            assert!(inspector.contains("PTY"), "{inspector}");
            assert!(!inspector.contains("Conversation"));
            assert!(!inspector.contains("SELECTED WORK"));
            if key.ends_with(":t1") {
                assert!(inspector.find("TITLE-END") < inspector.find("Goal"));
                assert!(inspector.contains("TITLE-END"));
                assert!(inspector.contains("GOAL-END"), "{inspector}");
                assert!(inspector.find("GOAL-END") < inspector.find("Worker"));
                assert!(
                    inspector
                        .lines()
                        .any(|line| line.contains("Worker") && line.contains("done"))
                );
                assert!(
                    inspector
                        .lines()
                        .any(|line| line.contains("Reviewer") && line.contains("working"))
                );
                assert_eq!(
                    inspector
                        .lines()
                        .rfind(|line| !line.trim().is_empty())
                        .unwrap()
                        .trim(),
                    "committed as d34db33f"
                );
                assert!(!inspector.contains("Worker result"));
                assert!(!inspector.contains("Review result"));
                assert!(!inspector.contains("turn finished"));
            }
            assert!(!inspector.contains("Unrelated private mail"));
            assert!(!inspector.contains("Obsolete exchange"));
            if key == ORCHESTRATOR && height == 40 {
                assert!(
                    inspector.contains("Current question")
                        && inspector.contains("Earlier response")
                );
                assert!(inspector.find("Newest reply") < inspector.find("Current question"));
            }
            if key == crate::lean::PLANNER {
                assert!(!inspector.contains("Published plan"));
            }
            assert_eq!(app.input.text, "Unsent 👩‍💻 é draft");
        }

        app.key(key_press(KeyCode::Char('Z')));
        assert_eq!(app.navigation.screen, Screen::Graph);
        if width == 80 {
            let hit = app
                .inspector_hits
                .iter()
                .find_map(|(area, action)| {
                    matches!(action, InspectorAction::Pty(role) if role == "reviewer:t1")
                        .then_some(*area)
                })
                .unwrap();
            app.mouse(event::MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hit.x,
                row: hit.y,
                modifiers: KeyModifiers::NONE,
            });
        } else {
            app.key(key_press(KeyCode::Char('t')));
        }
        assert_eq!(
            app.navigation.target,
            WorkbenchTarget::Agent("reviewer:t1".into())
        );
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
        assert!(!app.navigation.presentation().native_input);
    }
}

#[test]
fn merged_dock_and_role_tabs_keep_modal_pointer_ownership() {
    for target in ["worker:t1", "reviewer:t1"] {
        let mut app = test_app();
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            change_kind: crate::lean::tasks::ChangeKind::Code,
            ..Default::default()
        });
        app.input = InputBuffer::with_text("Retained 👩‍💻 é");
        app.open_details(target.into());
        app.workbench_select_tab(WorkbenchTab::Summary);
        let _native = app.bind_native_input_for_test();
        let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let tab = app.workbench_tabs[1];
        app.navigation
            .update_presentation(|state| state.native_input = true);
        app.show_help(Help::Chat);
        let navigation = app.navigation.clone();
        app.workbench_dragging = true;
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::ScrollDown,
        ] {
            app.mouse(event::MouseEvent {
                kind,
                column: tab.0.x,
                row: tab.0.y,
                modifiers: KeyModifiers::NONE,
            });
        }
        app.paste("blocked");
        assert_eq!(app.navigation, navigation);
        assert!(!app.workbench_dragging);
        assert!(app.native_input_blocked());
        assert_eq!(app.input.text, "Retained 👩‍💻 é");
        app.key(key_press(KeyCode::Esc));
        app.mouse(event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: tab.0.x,
            row: tab.0.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.navigation.presentation().tab, tab.1);
        assert_eq!(app.details.as_ref().unwrap().key, target);
        assert!(!app.native_focused());
        app.key(key_press(KeyCode::Tab));
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
        assert_eq!(app.input.text, "Retained 👩‍💻 é");
    }
}

#[test]
fn merged_scope_dock_scroll_and_click_resume_after_help() {
    let mut app = test_app();
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((
        1,
        crate::lean::interview::Question {
            id: "merge-scope".into(),
            context: "Scope".into(),
            question: "Confirm?".into(),
            options: vec![crate::lean::interview::Choice {
                label: "Confirm".into(),
                description: "Proceed".into(),
            }],
        },
    ));
    app.view.scope_confirmation_summary = Some(
        (0..80)
            .map(|index| format!("REQ{index:03} 👩‍💻 é\n"))
            .collect(),
    );
    app.input = InputBuffer::with_text("session draft 👩‍💻 é");
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.interview_visible());
    app.key(key_press(KeyCode::Esc));
    assert!(!app.interview_visible());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let hit = app
        .direction_choices
        .iter()
        .find(|(_, action)| matches!(action, render::direction::Action::Review))
        .unwrap()
        .0;
    let pointer = |kind| event::MouseEvent {
        kind,
        column: hit.x + 1,
        row: hit.y + 1,
        modifiers: KeyModifiers::NONE,
    };
    app.show_help(Help::Chat);
    app.mouse(pointer(MouseEventKind::Down(MouseButton::Left)));
    app.mouse(pointer(MouseEventKind::ScrollDown));
    app.paste("blocked");
    assert!(!app.interview_visible());
    app.key(key_press(KeyCode::Esc));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(terminal_text(&terminal).contains("REQ000"));
    let offset = app.offset;
    app.mouse(pointer(MouseEventKind::ScrollDown));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!terminal_text(&terminal).contains("REQ000"));
    assert!(!app.interview_visible());
    app.mouse(pointer(MouseEventKind::Down(MouseButton::Left)));
    assert!(app.interview_visible());
    app.workbench_dragging = true;
    app.mouse(pointer(MouseEventKind::ScrollDown));
    assert!(!app.workbench_dragging);
    app.key(key_press(KeyCode::Down));
    assert!(!app.interview_forms[&app.active_conversation_key()].sending);
    assert_eq!(app.offset, offset);
    assert_eq!(app.input.text, "session draft 👩‍💻 é");
}

#[test]
fn pending_question_autofocuses_for_immediate_interaction() {
    let question = serde_json::json!({
        "seq": 10,
        "kind": "interview_question",
        "payload": {
            "id": "q-auto",
            "context": "Choose an option.",
            "question": "Which option should we take?",
            "options": [
                {"label": "First option", "description": "Take option 1"},
                {"label": "Second option", "description": "Take option 2"}
            ]
        }
    });

    // From Canvas (Graph) and from Workbench (Session / Conversation), a new
    // pending question autofocuses immediately so arrow keys and Enter act on it.
    for in_workbench in [false, true] {
        let mut app = test_app();
        if in_workbench {
            app.open_details("conversation".into());
            app.navigation
                .update_presentation(|p| p.tab = WorkbenchTab::Conversation);
            app.navigation.focus = NavigationFocus::WorkbenchContent;
        }
        app.view.workflow_phase = Some("interview".into());
        app.view.apply(&question);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(
            app.interview_visible(),
            "pending question should autofocus (in_workbench={in_workbench})"
        );
        app.key(key_press(KeyCode::Down));
        assert_eq!(
            app.interview_forms[&app.active_conversation_key()].selected,
            1
        );
        app.key(key_press(KeyCode::Esc));
        assert!(!app.interview_visible());
        // Dismissed question stays unfocused on later frames until refocused.
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!app.interview_visible());
    }

    // Active overlays, composer editing, and earlier queued approvals are not
    // interrupted by an incoming question.
    let mut with_help = test_app();
    with_help.show_help(Help::Chat);
    with_help.view.workflow_phase = Some("interview".into());
    with_help.view.apply(&question);
    with_help.sync_interview();
    assert!(!with_help.interview_visible());

    let mut behind_approval = chat_app_with_a_queued_approval();
    behind_approval.view.workflow_phase = Some("interview".into());
    behind_approval.view.apply(&question);
    behind_approval.sync_interview();
    assert!(!behind_approval.interview_visible());
}
/// Which option of the queued decision `id` the frontend has raised as the one
/// a confirm posts, which is the option the dock highlights: the same record
/// the dock reads, since a head nobody moved keeps the answer it arrived with.
pub(in crate::lean::tui) fn raised(app: &App, id: &decision_queue::QueueId) -> usize {
    app.raised_options
        .get(&(app.active_conversation_key(), id.clone()))
        .copied()
        .unwrap_or(0)
}

/// The chat surface with one CLI approval waiting as the head of the decision
/// queue: the two options a dialog offers, nothing written to send, and the
/// focus the queue's rule reads.
pub(in crate::lean::tui) fn chat_app_with_a_queued_approval() -> App {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&serde_json::json!({
        "seq": 3,
        "kind": "approval_requested",
        "payload": {
            "request": "capture",
            "role": "worker:t1",
            "provider": "codex",
            "summary": "Run the capture check",
            "decider": "user",
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow_once"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }
    }));
    app
}

/// The chat surface with a session completion at the head of the queue instead
/// of a dialog: the actions the daemon's completion event offers, in the order
/// it offers them, so a digit names the action the dock shows beside it. A
/// completion queued behind another decision is the subject of
/// `a_digit_behind_the_head_is_text_and_not_an_action`.
pub(in crate::lean::tui) fn chat_app_with_a_queued_completion() -> App {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&serde_json::json!({
        "seq": 9,
        "kind": "session_completed",
        "payload": {"branch": "session/demo",
                    "summary": "The work is committed on the session branch."}
    }));
    app
}

/// The interview-question event a queue question head is built from, at the
/// sequence that queues it.
pub(in crate::lean::tui) fn interview_question_event(seq: u64) -> serde_json::Value {
    serde_json::json!({"seq": seq, "kind": "interview_question",
        "payload": {"id": "scope", "context": "Confirm the work scope.",
            "question": "Which scope should the team take?",
            "options": [{"label": "Queue only"}, {"label": "Queue and render"}]}})
}

/// The chat surface with an interview question waiting as the head of the
/// decision queue: its form exists and has not been answered, and it is not on
/// screen, so the head's keys are held by the queue's rule rather than by the
/// form's own keyboard.
pub(in crate::lean::tui) fn chat_app_with_a_queued_question() -> App {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&interview_question_event(5));
    app.sync_interview();
    app
}

#[path = "tests/check_agents.rs"]
mod check_agents;
#[path = "tests/pixels.rs"]
mod pixels;
#[path = "tests/planning_addresses.rs"]
mod planning_addresses;
#[path = "tests/workbench_regressions.rs"]
mod workbench_regressions;

#[test]
fn the_look_of_the_graph_is_the_one_chosen_last() {
    use crate::lean::preferences::{Kept, Preferences};
    let config = tempfile::tempdir().unwrap();
    let start = || {
        let mut app = test_app();
        app.keep_preferences(Kept::at(config.path()));
        app
    };
    let mut app = start();
    assert!(!app.office_view);
    app.run_workflow(Command::ToggleOfficeView);
    assert!(start().office_view);
    app.run_workflow(Command::ToggleOfficeView);
    assert!(!start().office_view);
    // Where nothing can be kept the choice holds until the end, and says so.
    let file = config.path().join("file");
    std::fs::write(&file, "").unwrap();
    app.keep_preferences(Kept::at(&file));
    app.run_workflow(Command::ToggleOfficeView);
    assert!(app.office_view);
    let notice = app.notice.clone().unwrap();
    assert!(notice.contains("only until you leave"), "{notice}");
    // Tests and other screens without a place to keep it change nothing.
    let mut app = test_app();
    app.run_workflow(Command::ToggleOfficeView);
    assert_eq!(app.notice.as_deref(), Some("Graph style: office"));
    assert_eq!(Kept::at(config.path()).read(), Preferences::default());
}
