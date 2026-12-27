use super::*;
use crate::lean::terminal::{Input, Screen};
use std::sync::mpsc::{self, SyncSender};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub screen: Option<Screen>,
    pub error: Option<String>,
    /// Why there is no screen, when that is an ordinary state and no error.
    pub absent: Option<String>,
}
pub(super) enum Command {
    Input(Input),
    Resize(u16, u16),
    Retry,
}

/// Placeholders of an empty terminal.
pub(super) const ENDED: &str = "this session has ended";
pub(super) const UNREPORTED: &str = "the agent has not reported a session yet";

mod app;
mod render;
mod session;
pub(super) use self::render::render;

pub(super) struct View {
    state: Arc<std::sync::Mutex<Snapshot>>,
    commands: SyncSender<Command>,
    stop: Arc<AtomicBool>,
    dimensions: (u16, u16),
    identity: String,
}

#[cfg(test)]
pub(super) fn capture_fixture_view(
    screen: crate::lean::terminal::Screen,
    error: Option<String>,
) -> View {
    let (commands, _receiver) = mpsc::sync_channel(8);
    View {
        state: Arc::new(std::sync::Mutex::new(Snapshot {
            absent: None,
            screen: Some(screen.clone()),
            error,
        })),
        commands,
        stop: Arc::new(AtomicBool::new(false)),
        dimensions: (screen.columns, screen.rows),
        identity: "capture-session:run:0".into(),
    }
}

#[cfg(test)]
pub(super) fn bind_capture_owner(view: &mut View, identity: &str) {
    view.identity = identity.to_owned();
}

#[cfg(test)]
pub(super) fn capture_fixture_state(view: &View) -> (bool, bool, bool) {
    view.state
        .lock()
        .map(|snapshot| {
            let has_cells = snapshot
                .screen
                .as_ref()
                .is_some_and(|screen| !screen.cells.is_empty());
            let empty_screen = snapshot
                .screen
                .as_ref()
                .is_some_and(|screen| screen.cells.is_empty());
            (
                has_cells && snapshot.error.is_none(),
                empty_screen,
                snapshot.error.is_some(),
            )
        })
        .unwrap_or((false, false, false))
}

#[cfg(test)]
mod tests {
    use super::session::call_input;
    use super::*;
    use crate::lean::daemon::{TerminalRequest, socket};
    use crate::lean::store::SessionInfo;
    use crate::test_resources::tempdir;
    use crossterm::event::KeyEvent;
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::{json, to_value};
    use std::os::unix::net::UnixListener;
    use std::sync::Mutex;
    use std::thread::{sleep, spawn};
    use std::time::Instant;

    #[test]
    fn visible_modals_isolate_keys_and_paste_from_live_and_preview_pty() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        for native in [false, true] {
            for modal in ["config", "unblock", "consent", "filters"] {
                let mut app = App::test_app();
                app.navigation.screen = crate::lean::tui::Screen::Workbench;
                app.navigation.target = WorkbenchTarget::Session;
                app.navigation.focus = NavigationFocus::WorkbenchTerminal;
                app.details = Some(Details::new("conversation".into()));
                let received = app.bind_native_input_for_test();
                app.navigation
                    .update_presentation(|state| state.native_input = native);
                match modal {
                    "config" => {
                        app.config_editor = Some(
                            config::ConfigEditor::new(
                                include_str!("../../../examples/antislop.toml"),
                                "/unused/antislop.toml".into(),
                            )
                            .unwrap(),
                        )
                    }
                    "unblock" => app.unblock = Some(unblock::Unblock::orchestrator()),
                    "filters" => app.graph_filters = Some(Default::default()),
                    "consent" => {
                        app.recovery_consent = Some(consent::RecoveryConsent {
                            plan: "p".into(),
                            task: "t".into(),
                            status: "needs_user".into(),
                            target: "target".into(),
                            base: "base".into(),
                            result: "result".into(),
                            token: "token".into(),
                            require_all: false,
                            files: vec![("file".into(), true)],
                            selected: 0,
                            scroll: 0,
                            confirming: false,
                            error: None,
                        })
                    }
                    _ => unreachable!(),
                }
                assert!(!app.native_focused(), "{modal}");
                app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
                assert_eq!(
                    app.navigation.presentation().native_input,
                    native,
                    "{modal}"
                );
                app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
                app.paste("MODAL-ONLY 👩‍💻");
                app.mouse(event::MouseEvent {
                    kind: event::MouseEventKind::ScrollDown,
                    column: 2,
                    row: 2,
                    modifiers: KeyModifiers::NONE,
                });
                app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                assert!(
                    received.try_recv().is_err(),
                    "{modal} sent modal input to PTY"
                );
                if modal == "config" {
                    let editor = app.config_editor.as_ref().unwrap();
                    assert!(
                        editor.fields[editor.selected]
                            .input
                            .text
                            .contains("MODAL-ONLY")
                    );
                }
            }
        }
    }

    #[test]
    fn workbench_native_mode_routes_global_shortcuts_and_only_ctrl_bracket_exits() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        let mut details = Details::new("conversation".into());
        details.native_areas[0] = Rect::new(1, 1, 50, 12);
        app.details = Some(details);
        let received = app.bind_native_input_for_test();
        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(app.native_focused());
        let forwarded = [
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            // This distinct KeyEvent is forwarded; a terminal decoder may
            // encode Ctrl+5 identically to Ctrl+], which is not solvable here.
            KeyEvent::new(KeyCode::Char('5'), KeyModifiers::CONTROL),
        ];
        let letters = keymap::GLOBAL
            .iter()
            .map(|binding| binding.key)
            .chain(keymap::WORKBENCH.iter().map(|(key, _)| *key))
            .map(|key| KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
        for key in forwarded.into_iter().chain(letters) {
            app.key(key);
            assert!(matches!(
                received.try_recv(),
                Ok(Command::Input(Input::Key { event })) if event == key
            ));
            assert!(app.native_focused());
            assert!(app.picker.is_none());
        }
        app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
        assert!(!app.native_focused());
        assert!(received.try_recv().is_err());
        assert!(app.picker.is_none());
        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(app.native_focused());
        app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(app.native_focused());
    }

    #[test]
    fn fresh_task_identity_retires_cached_session_and_history_stays_explicit() {
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        let mut details = Details::new("worker:t1".into());
        details.task =
            Some(json!({"round":1,"native_sessions":[{"role":"worker:t1","session_id":"new"}]}));
        details.fetched_events = 10;
        details.native_areas[0] = Rect::new(1, 1, 40, 10);
        app.details = Some(details);
        app.workbench_select_tab(WorkbenchTab::Pty);
        app.workbench_sessions = vec![crate::lean::store::SessionInfo {
            turn_id: "old-turn".into(),
            plan_id: None,
            role: "worker:t1".into(),
            provider: "codex".into(),
            session_id: Some("old".into()),
            status: "done".into(),
            error: None,
            upto_message: 0,
            started_ms: 1,
            finished_ms: Some(2),
            pid: None,
            profile: None,
            switched_to: None,
        }];
        app.workbench_sessions_after = 5;
        let key = (app.active_conversation_key(), "worker:t1".to_owned());
        let (commands, _received) = mpsc::sync_channel(8);
        let stopped = Arc::new(AtomicBool::new(false));
        app.native_views.insert(
            key.clone(),
            View {
                state: Arc::new(std::sync::Mutex::new(Snapshot::default())),
                commands,
                stop: stopped.clone(),
                dimensions: (40, 10),
                identity: "old:run:0".into(),
            },
        );
        app.navigation
            .update_presentation(|state| state.native_input = true);
        app.sync_native_views();
        assert!(stopped.load(Ordering::SeqCst));
        assert_eq!(app.native_views[&key].identity, "new:1");
        assert!(!app.navigation.presentation().native_input);
        // A more recent owner snapshot may supersede the older task snapshot.
        app.workbench_sessions_after = 20;
        app.workbench_sessions[0].session_id = Some("newer".into());
        app.sync_native_views();
        assert_eq!(app.native_views[&key].identity, "newer:1");
        app.details.as_mut().unwrap().selected_round = Some(0);
        app.sync_native_views();
        assert!(
            app.native_views.is_empty(),
            "history never silently binds the live role"
        );
        app.details.as_mut().unwrap().resume_round = true;
        app.sync_native_views();
        assert_eq!(
            app.native_views[&(app.active_conversation_key(), "worker:t1#r0".into())].identity,
            "round:0"
        );
    }

    #[test]
    fn workbench_uses_the_pinned_agents_session_identity_not_the_content_task() {
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.update_presentation(|presentation| {
            presentation.tab = WorkbenchTab::Pty;
            presentation.terminal_owner = Some("worker:t1".into());
            presentation.pinned = true;
        });
        app.workbench_sessions = vec![
            crate::lean::store::SessionInfo {
                turn_id: "orchestrator-turn".into(),
                plan_id: None,
                role: "orchestrator".into(),
                provider: "codex".into(),
                session_id: Some("orch-1".into()),
                status: "running".into(),
                error: None,
                upto_message: 0,
                started_ms: 0,
                finished_ms: None,
                pid: None,
                profile: None,
                switched_to: None,
            },
            crate::lean::store::SessionInfo {
                turn_id: "turn-1".into(),
                plan_id: None,
                role: "worker:t1".into(),
                provider: "codex".into(),
                session_id: Some("cli-1".into()),
                status: "running".into(),
                error: None,
                upto_message: 0,
                started_ms: 1,
                finished_ms: None,
                pid: None,
                profile: None,
                switched_to: None,
            },
        ];
        let mut details = Details::new("conversation".into());
        details.task = Some(
            json!({"round":99,"native_sessions":[{"role":"orchestrator","session_id":"wrong"}]}),
        );
        details.native_areas[0] = Rect::new(1, 1, 40, 10);
        app.details = Some(details);
        let (commands, _received) = mpsc::sync_channel(8);
        let view = View {
            state: Arc::new(std::sync::Mutex::new(Snapshot {
                absent: None,
                screen: Some(screen("pinned worker output")),
                error: None,
            })),
            commands,
            stop: Arc::new(AtomicBool::new(false)),
            dimensions: (40, 10),
            identity: "cli-1:run:0".into(),
        };
        let active = app.active_conversation_key();
        app.native_views
            .insert((active.clone(), "worker:t1".into()), view);
        app.sync_native_views();
        assert!(
            app.native_views
                .contains_key(&(active.clone(), "worker:t1".into()))
        );
        assert!(
            !app.native_views
                .contains_key(&(active, "orchestrator".into()))
        );
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let output = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert_eq!(app.workbench_terminal_owner(), "worker:t1");
        assert!(output.contains("pinned worker output"), "{output}");
        assert!(app.navigation.presentation().pinned);
    }
    #[test]
    fn resize_while_waiting_for_a_session_is_used_by_the_next_open() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let (arrived, first) = mpsc::sync_channel(1);
        let (resume, ready) = mpsc::sync_channel(1);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request: crate::lean::daemon::RequestEnvelope =
                crate::transport::read(&mut std::io::BufReader::new(stream.try_clone().unwrap()))
                    .unwrap()
                    .unwrap();
            let request = request.request;
            assert!(matches!(
                request,
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    columns: 80,
                    rows: 24,
                    ..
                })
            ));
            arrived.send(()).unwrap();
            ready.recv_timeout(Duration::from_secs(120)).unwrap();
            crate::transport::write(
                &mut stream,
                &json!({"error":"native session has not started","data":null}),
            )
            .unwrap();
            drop(stream);
            let mut opened = false;
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                let request: crate::lean::daemon::RequestEnvelope = crate::transport::read(
                    &mut std::io::BufReader::new(stream.try_clone().unwrap()),
                )
                .unwrap()
                .unwrap();
                let request = request.request;
                let detached = matches!(
                    request,
                    Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach { .. })
                );
                let value = match request {
                    Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                        columns,
                        rows,
                        ..
                    }) => {
                        assert_eq!((columns, rows), (40, 8));
                        opened = true;
                        let mut value = screen("ready");
                        value.columns = columns;
                        value.rows = rows;
                        serde_json::to_value(value).unwrap()
                    }
                    _ => Value::Null,
                };
                crate::transport::write(&mut stream, &json!({"data":value,"error":null})).unwrap();
                if detached {
                    assert!(opened);
                    break;
                }
            }
        });
        let mut view = View::start(
            Client::at(directory.path()),
            "conversation".into(),
            "worker".into(),
            80,
            24,
            super::update_channel(256).0,
            "fixture".into(),
        );
        first.recv_timeout(Duration::from_secs(120)).unwrap();
        view.resize(40, 8);
        resume.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(screen) = &view.state.lock().unwrap().screen {
                assert_eq!((screen.columns, screen.rows), (40, 8));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "session did not open after resize"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(view);
        server.join().unwrap();
    }
    #[test]
    fn first_attachment_waits_for_the_actual_panel_dimensions() {
        let directory = crate::test_resources::tempdir();
        let (mut app, _) = App::test_app_with_client(Client::at(directory.path()));
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        let mut details = Details::new("orchestrator".into());
        details.task = Some(json!({"turns":[{"role":"orchestrator","session_id":"managed"}]}));
        app.details = Some(details);
        app.workbench_select_tab(WorkbenchTab::Pty);
        app.sync_native_views();
        assert!(app.native_views.is_empty());
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let panel = app.details.as_ref().unwrap().native_areas[0];
        let controller = &app.native_views[&(app.active_conversation_key(), "orchestrator".into())];
        assert_eq!(controller.dimensions, (panel.width, panel.height));
        assert!(panel.width > 1 && panel.height > 1);
    }
    #[test]
    fn overview_follows_session_rotation_without_reusing_a_stale_screen() {
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        let mut details = Details::new("orchestrator".into());
        details.task =
            Some(json!({"round":1,"native_sessions":[{"role":"orchestrator","session_id":"old"}]}));
        details.native_focus = true;
        details.native_areas[0] = Rect::new(1, 1, 78, 20);
        app.details = Some(details);
        let (commands, _received) = mpsc::sync_channel(8);
        let state = Arc::new(std::sync::Mutex::new(Snapshot {
            absent: None,
            screen: Some(screen("old-screen")),
            error: None,
        }));
        let stopped = Arc::new(AtomicBool::new(false));
        let key = (app.active_conversation_key(), "orchestrator".to_owned());
        app.native_views.insert(
            key.clone(),
            View {
                state: state.clone(),
                commands,
                stop: stopped.clone(),
                dimensions: (80, 24),
                identity: "old:".into(),
            },
        );
        app.sync_native_views();
        assert!(Arc::ptr_eq(&state, &app.native_views[&key].state));
        assert!(app.details.as_ref().unwrap().native_focus);
        app.details.as_mut().unwrap().task.as_mut().unwrap()["round"] = 2.into();
        // Root-role run indices are history positions, not new sessions.
        app.sync_native_views();
        assert!(Arc::ptr_eq(&state, &app.native_views[&key].state));
        assert!(app.details.as_ref().unwrap().native_focus);
        app.details.as_mut().unwrap().task.as_mut().unwrap()["native_sessions"][0]["session_id"] =
            "new".into();
        app.sync_native_views();
        assert!(stopped.load(Ordering::SeqCst));
        assert_eq!(app.native_views[&key].identity, "new:");
        let details = app.details.as_ref().unwrap();
        assert!(!details.native_focus);
        assert!(details.native["orchestrator"].screen.is_none());
        // A new round with no turn yet must not use stale session metadata.
        app.details.as_mut().unwrap().task.as_mut().unwrap()["native_sessions"] = json!([]);
        app.sync_native_views();
        assert_eq!(app.native_views[&key].identity, "waiting:");
        assert!(
            app.details.as_ref().unwrap().native["orchestrator"]
                .screen
                .is_none()
        );
    }

    #[test]
    fn graph_card_does_not_attach_a_cli_pty() {
        let mut app = App::test_app();
        app.set_focus(Focus::Graph);
        app.graph_viewport = Some((120, 48));
        app.view.tasks = vec![crate::lean::tui::view::TaskRow {
            id: "t1".into(),
            ..Default::default()
        }];
        app.view
            .agents
            .insert("worker:t1".into(), Default::default());
        app.selected = "worker:t1".into();
        app.graph_expanded = Some(app.selected.clone());
        app.graph_tab = 1;
        let mut details = Details::new(app.selected.clone());
        details.switch_tab(crate::lean::tui::details::CONVERSATION);
        app.details = Some(details);
        let mut terminal = Terminal::new(TestBackend::new(120, 48)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.native_views.is_empty());
        assert!(!app.native_focused());
    }

    #[test]
    fn the_expanded_card_grows_and_shrinks_with_an_animation() {
        use std::time::Instant;
        let mut app = App::test_app();
        app.animate_graph = true;
        app.set_focus(Focus::Graph);
        app.graph_viewport = Some((120, 48));
        app.view.tasks = vec![crate::lean::tui::view::TaskRow {
            id: "t1".into(),
            ..Default::default()
        }];
        app.view
            .agents
            .insert("worker:t1".into(), Default::default());
        app.selected = "worker:t1".into();
        let width = |app: &mut App| {
            let (key, step) = app.graph_expansion();
            (key.is_some(), step)
        };
        let key = app.selected.clone();
        app.graph_anim = Some((key.clone(), true, Instant::now()));
        let (open, step) = width(&mut app);
        assert!(
            open && step < crate::lean::tui::graph::FULL_STEP,
            "opening starts small"
        );
        std::thread::sleep(std::time::Duration::from_millis(260));
        assert_eq!(width(&mut app), (true, crate::lean::tui::graph::FULL_STEP));
        app.graph_anim = Some((key, false, Instant::now()));
        let (open, step) = width(&mut app);
        assert!(open && step > 0, "closing still shows the shrinking card");
        std::thread::sleep(std::time::Duration::from_millis(260));
        assert!(!width(&mut app).0);
    }

    #[test]
    fn workbench_pty_retains_each_explicit_options_stage() {
        use crossterm::event::KeyEvent;

        let mut app = App::test_app();
        app.set_focus(Focus::Graph);
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent("worker:options".into());
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        app.view.tasks = vec![crate::lean::tui::view::TaskRow {
            id: "options".into(),
            kind: "options".into(),
            round: 1,
            ..Default::default()
        }];
        let mut details = Details::new("worker:options".into());
        details.switch_tab(crate::lean::tui::details::CONVERSATION);
        details.task_uuid = Some("task-uuid".into());
        details.task = Some(json!({
            "round": 1,
            "native_sessions": [
                {"role": "worker:task-uuid", "session_id": "worker-session"},
                {"role": "reviewer:task-uuid", "session_id": "reviewer-session"}
            ]
        }));
        details.native_areas[0] = Rect::new(1, 1, 40, 10);
        app.details = Some(details);
        let mut terminal = Terminal::new(TestBackend::new(120, 48)).unwrap();
        let mut previous: Option<Arc<AtomicBool>> = None;

        for (phase, role) in [
            ("working", "worker"),
            ("reviewing", "reviewer"),
            ("working", "worker"),
        ] {
            app.view.tasks[0].status = phase.into();
            let address = format!("{role}:options");
            app.navigation.target = WorkbenchTarget::Agent(address.clone());
            app.navigation.update_presentation(|presentation| {
                presentation.native_input = false;
                presentation.tab = WorkbenchTab::Pty;
            });
            app.details.as_mut().unwrap().key = address;
            let (commands, received) = mpsc::sync_channel(8);
            let stopped = Arc::new(AtomicBool::new(false));
            let marker = format!("{role}-pty");
            let key = (app.active_conversation_key(), format!("{role}:task-uuid"));
            app.native_views.insert(
                key.clone(),
                View {
                    state: Arc::new(std::sync::Mutex::new(Snapshot {
                        absent: None,
                        screen: Some(screen(&marker)),
                        error: None,
                    })),
                    commands,
                    stop: stopped.clone(),
                    dimensions: (40, 10),
                    identity: format!("{role}-session:1"),
                },
            );

            terminal.draw(|frame| app.draw(frame)).unwrap();
            let rendered = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(rendered.contains(&marker), "{phase}: {rendered}");
            assert_eq!(app.native_views.len(), 1);
            assert!(app.native_views.contains_key(&key));
            assert_eq!(
                app.navigation.target,
                WorkbenchTarget::Agent(format!("{role}:options"))
            );
            if let Some(previous) = previous {
                assert!(previous.load(Ordering::SeqCst));
                assert!(!app.native_focused(), "role changes must leave typing mode");
            }
            previous = Some(stopped);
            // The snapshot stays under the card's key, while commands use
            // the selected agent's UUID and its own session identity.
            assert!(
                app.details
                    .as_ref()
                    .unwrap()
                    .native
                    .contains_key(&format!("{role}:task-uuid"))
            );
            while received.try_recv().is_ok() {}
            if !app.native_focused() {
                app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
            }
            assert!(app.native_focused());
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(matches!(
                received.try_recv(),
                Ok(Command::Input(Input::Key { event })) if event.code == KeyCode::Enter
            ));
            app.paste("answer");
            assert!(matches!(
                received.try_recv(),
                Ok(Command::Input(Input::Paste { text })) if text == "answer"
            ));
            app.native_send(Input::Scroll { lines: 2 });
            assert!(matches!(
                received.try_recv(),
                Ok(Command::Input(Input::Scroll { lines: 2 }))
            ));
            app.native_retry();
            assert!(matches!(received.try_recv(), Ok(Command::Retry)));
        }
    }

    #[test]
    fn a_lost_input_acknowledgement_reuses_the_same_sequence() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let server = std::thread::spawn(move || {
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let request: Value = crate::transport::read(&mut std::io::BufReader::new(
                    stream.try_clone().unwrap(),
                ))
                .unwrap()
                .unwrap();
                let request = &request["request"];
                assert_eq!(request["op"], "terminal_input");
                assert_eq!(request["sequence"], 7);
                assert_eq!(request["input"]["text"], "draft 👩‍💻");
                if attempt == 1 {
                    crate::transport::write(&mut stream, &json!({"data":null,"error":null}))
                        .unwrap();
                }
                // First delivery was accepted; emulate losing only its reply.
            }
        });
        call_input(
            &Client::at(directory.path()),
            &Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                conversation: "conversation".into(),
                role: "worker".into(),
                handle: "view".into(),
                sequence: 7,
                input: Input::Paste {
                    text: "draft 👩‍💻".into(),
                },
            }),
        )
        .unwrap();
        server.join().unwrap();
    }
    #[test]
    fn closing_a_view_delivers_accepted_input_before_detaching() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let (finished, result) = mpsc::sync_channel(1);
        let server = std::thread::spawn(move || {
            let mut sequences = vec![];
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                let request: crate::lean::daemon::RequestEnvelope = crate::transport::read(
                    &mut std::io::BufReader::new(stream.try_clone().unwrap()),
                )
                .unwrap()
                .unwrap();
                let request = request.request;
                let detach = matches!(
                    request,
                    Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach { .. })
                );
                let data = match request {
                    Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                        ..
                    }) => serde_json::to_value(screen("ready")).unwrap(),
                    Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                        sequence,
                        ..
                    }) => {
                        sequences.push(sequence);
                        Value::Null
                    }
                    _ => Value::Null,
                };
                crate::transport::write(&mut stream, &json!({"data":data,"error":null})).unwrap();
                if detach {
                    finished.send(sequences).unwrap();
                    break;
                }
            }
        });
        let view = View::start(
            Client::at(directory.path()),
            "conversation".into(),
            "worker".into(),
            80,
            24,
            super::update_channel(256).0,
            "fixture".into(),
        );
        let deadline = Instant::now() + Duration::from_secs(120);
        while view.state.lock().unwrap().screen.is_none() {
            assert!(Instant::now() < deadline, "terminal did not open");
            std::thread::sleep(Duration::from_millis(5));
        }
        for text in ["first", "second", "third"] {
            view.send(Command::Input(Input::Paste { text: text.into() }))
                .unwrap();
        }
        drop(view);
        assert_eq!(
            result.recv_timeout(Duration::from_secs(120)).unwrap(),
            [1, 2, 3]
        );
        server.join().unwrap();
    }
    enum ServerReply {
        Data(Value),
        Error(String),
        Drop,
    }

    #[derive(Default)]
    struct SocketFixture {
        opens: Vec<(bool, std::time::Instant)>,
        detaches: Vec<String>,
        inputs: Vec<(String, u64, String)>,
        resizes: Vec<(String, u16, u16)>,
        open_count: usize,
        read_failed: bool,
        input_failed: bool,
        resize_failed: bool,
        gap_failed: bool,
        scroll_failed: bool,
        mouse_failed: bool,
        accepted: Vec<(String, u64)>,
        restorable: bool,
    }

    fn input_label(input: &Input) -> String {
        match input {
            Input::Paste { text } => text.clone(),
            Input::Key { event } => format!("key:{:?}", event.code),
            Input::Scroll { lines } => format!("scroll:{lines}"),
            Input::Mouse { .. } => "mouse".into(),
        }
    }

    fn screen_for(handle: &str, text: &str, error: Option<String>) -> Screen {
        Screen {
            handle: handle.into(),
            revision: 1,
            columns: 80,
            rows: 24,
            cursor: Some((0, 0)),
            error,
            cells: vec![crate::lean::terminal::Cell {
                x: 0,
                y: 0,
                text: text.into(),
                width: 2,
                foreground: Some([255, 0, 0]),
                background: None,
                modifiers: 16,
            }],
        }
    }

    fn serve_socket(
        listener: std::os::unix::net::UnixListener,
        shared: Arc<Mutex<SocketFixture>>,
        mut handler: impl FnMut(&mut SocketFixture, Request) -> ServerReply,
    ) {
        loop {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let read_result: std::result::Result<
                Option<crate::lean::daemon::RequestEnvelope>,
                crate::Error,
            > = crate::transport::read(&mut std::io::BufReader::new(stream.try_clone().unwrap()));
            let Ok(Some(envelope)) = read_result else {
                continue;
            };
            let reply = {
                let mut fixture = shared.lock().unwrap();
                handler(&mut fixture, envelope.request)
            };
            match reply {
                ServerReply::Data(value) => {
                    let _ = crate::transport::write(
                        &mut stream,
                        &json!({"data": value, "error": null}),
                    );
                }
                ServerReply::Error(message) => {
                    let _ = crate::transport::write(
                        &mut stream,
                        &json!({"data": null, "error": message}),
                    );
                }
                ServerReply::Drop => {}
            }
        }
    }

    fn fixture_view(directory: &crate::test_resources::TestDir, updates: UpdateSender) -> View {
        View::start(
            Client::at(directory.path()),
            "conversation".into(),
            "worker".into(),
            80,
            24,
            updates,
            "fixture".into(),
        )
    }

    fn wait_for_handle(view: &View, handle: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if view
                .state
                .lock()
                .unwrap()
                .screen
                .as_ref()
                .is_some_and(|screen| screen.handle == handle)
            {
                return;
            }
            assert!(Instant::now() < deadline, "no screen for handle {handle}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Nothing to show and no error; the reason for that may be known.
    fn is_blank(view: &View) -> bool {
        let snapshot = view.state.lock().unwrap();
        snapshot.screen.is_none() && snapshot.error.is_none()
    }

    fn wait_for_snapshot_default(view: &View, shared: &Arc<Mutex<SocketFixture>>) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let opened_retry = shared.lock().unwrap().open_count >= 2;
            if opened_retry && is_blank(view) {
                return;
            }
            assert!(Instant::now() < deadline, "snapshot did not clear");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn rejected_labels(receiver: &super::UpdateReceiver) -> Vec<String> {
        let mut labels = Vec::new();
        while let Ok(update) = receiver.try_recv() {
            if let Update::NativeInputRejected { input, .. } = update {
                labels.push(input_label(&input));
            }
        }
        labels
    }

    #[test]
    fn handle_loss_recovers_on_read_input_and_resize() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    retry,
                    ..
                }) => {
                    fixture.open_count += 1;
                    fixture.opens.push((retry, Instant::now()));
                    ServerReply::Data(
                        serde_json::to_value(screen_for(
                            &format!("h{}", fixture.open_count),
                            "fresh",
                            None,
                        ))
                        .unwrap(),
                    )
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalRead {
                    handle,
                    ..
                }) => {
                    if !fixture.read_failed {
                        fixture.read_failed = true;
                        return ServerReply::Error("unknown or detached terminal handle".into());
                    }
                    let _ = handle;
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    handle,
                    sequence,
                    input,
                    ..
                }) => {
                    fixture.inputs.push((handle, sequence, input_label(&input)));
                    if !fixture.input_failed {
                        fixture.input_failed = true;
                        return ServerReply::Error("unknown or detached terminal handle".into());
                    }
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalResize {
                    handle,
                    columns,
                    rows,
                    ..
                }) => {
                    fixture.resizes.push((handle, columns, rows));
                    if !fixture.resize_failed {
                        fixture.resize_failed = true;
                        return ServerReply::Error("unknown or detached terminal handle".into());
                    }
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach {
                    handle,
                    ..
                }) => {
                    fixture.detaches.push(handle);
                    ServerReply::Data(Value::Null)
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, _receiver) = super::update_channel(256);
        let mut view = fixture_view(&directory, updates);
        // The first read fails, so the worker recovers to h2 on its own.
        wait_for_handle(&view, "h2");
        view.send(Command::Input(Input::Paste { text: "one".into() }))
            .unwrap();
        wait_for_handle(&view, "h3");
        view.resize(40, 8);
        wait_for_handle(&view, "h4");
        view.send(Command::Input(Input::Paste {
            text: "fresh".into(),
        }))
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = {
                let fixture = shared.lock().unwrap();
                fixture
                    .inputs
                    .iter()
                    .any(|(handle, seq, text)| handle == "h4" && *seq == 1 && text == "fresh")
            };
            if done {
                let fixture = shared.lock().unwrap();
                assert_eq!(
                    fixture
                        .opens
                        .iter()
                        .map(|(retry, _)| *retry)
                        .collect::<Vec<_>>(),
                    vec![false, true, true, true]
                );
                assert!(fixture.detaches.contains(&"h1".to_string()));
                assert!(fixture.detaches.contains(&"h2".to_string()));
                assert!(fixture.detaches.contains(&"h3".to_string()));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fresh input not delivered at sequence 1"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(view);
    }

    #[test]
    fn sequence_gap_recovers_without_replaying_the_failed_input() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    ..
                }) => {
                    fixture.open_count += 1;
                    ServerReply::Data(
                        serde_json::to_value(screen_for(
                            &format!("h{}", fixture.open_count),
                            "fresh",
                            None,
                        ))
                        .unwrap(),
                    )
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    handle,
                    sequence,
                    input,
                    ..
                }) => {
                    fixture.inputs.push((handle, sequence, input_label(&input)));
                    if sequence == 2 && !fixture.gap_failed {
                        fixture.gap_failed = true;
                        return ServerReply::Error("terminal input sequence has a gap".into());
                    }
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach {
                    handle,
                    ..
                }) => {
                    fixture.detaches.push(handle);
                    ServerReply::Data(Value::Null)
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        wait_for_handle(&view, "h1");
        view.send(Command::Input(Input::Paste {
            text: "first".into(),
        }))
        .unwrap();
        view.send(Command::Input(Input::Paste {
            text: "second".into(),
        }))
        .unwrap();
        wait_for_handle(&view, "h2");
        view.send(Command::Input(Input::Paste {
            text: "third".into(),
        }))
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = {
                let fixture = shared.lock().unwrap();
                fixture
                    .inputs
                    .iter()
                    .any(|(handle, seq, text)| handle == "h2" && *seq == 1 && text == "third")
            };
            if done {
                let fixture = shared.lock().unwrap();
                assert!(
                    !fixture
                        .inputs
                        .iter()
                        .any(|(handle, _, text)| handle == "h2" && text == "second")
                );
                break;
            }
            assert!(Instant::now() < deadline, "recovery input not delivered");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(rejected_labels(&receiver), vec!["second"]);
        drop(view);
    }

    #[test]
    fn lost_ack_retries_same_handle_and_unconfirmed_input_is_not_replayed() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    ..
                }) => {
                    fixture.open_count += 1;
                    ServerReply::Data(
                        serde_json::to_value(screen_for(
                            &format!("h{}", fixture.open_count),
                            "fresh",
                            None,
                        ))
                        .unwrap(),
                    )
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    handle,
                    sequence,
                    input,
                    ..
                }) => {
                    let label = input_label(&input);
                    let attempt = fixture
                        .inputs
                        .iter()
                        .filter(|(h, s, _)| *h == handle && *s == sequence)
                        .count()
                        + 1;
                    fixture
                        .inputs
                        .push((handle.clone(), sequence, label.clone()));
                    if attempt == 1 && !fixture.accepted.contains(&(handle.clone(), sequence)) {
                        fixture.accepted.push((handle.clone(), sequence));
                    }
                    match label.as_str() {
                        "draft" if attempt == 1 => ServerReply::Drop,
                        "unconfirmed" if attempt == 1 => ServerReply::Drop,
                        "unconfirmed" => ServerReply::Error("the daemon disconnected".into()),
                        "scroll:2" if !fixture.scroll_failed => {
                            fixture.scroll_failed = true;
                            ServerReply::Error("unknown or detached terminal handle".into())
                        }
                        "mouse" if !fixture.mouse_failed => {
                            fixture.mouse_failed = true;
                            ServerReply::Error("unknown or detached terminal handle".into())
                        }
                        _ => ServerReply::Data(Value::Null),
                    }
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach {
                    handle,
                    ..
                }) => {
                    fixture.detaches.push(handle);
                    ServerReply::Data(Value::Null)
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        wait_for_handle(&view, "h1");
        view.send(Command::Input(Input::Paste {
            text: "draft".into(),
        }))
        .unwrap();
        view.send(Command::Input(Input::Paste {
            text: "unconfirmed".into(),
        }))
        .unwrap();
        wait_for_handle(&view, "h2");
        view.send(Command::Input(Input::Scroll { lines: 2 }))
            .unwrap();
        wait_for_handle(&view, "h3");
        view.send(Command::Input(Input::Mouse {
            event: event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            },
        }))
        .unwrap();
        wait_for_handle(&view, "h4");
        view.send(Command::Input(Input::Paste {
            text: "after".into(),
        }))
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = {
                let fixture = shared.lock().unwrap();
                fixture
                    .inputs
                    .iter()
                    .any(|(handle, seq, text)| handle == "h4" && *seq == 1 && text == "after")
            };
            if done {
                let fixture = shared.lock().unwrap();
                assert!(
                    !fixture
                        .inputs
                        .iter()
                        .any(|(handle, _, text)| handle != "h1" && text == "unconfirmed")
                );
                assert_eq!(
                    fixture
                        .accepted
                        .iter()
                        .filter(|(handle, _)| handle == "h1")
                        .count(),
                    2
                );
                break;
            }
            assert!(Instant::now() < deadline, "recovery input not delivered");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(rejected_labels(&receiver), vec!["unconfirmed"]);
        drop(view);
    }

    #[test]
    fn no_restorable_session_clears_without_open_loop_then_new_view_attaches() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    ..
                }) => {
                    fixture.open_count += 1;
                    if fixture.open_count == 1 || fixture.restorable {
                        ServerReply::Data(
                            serde_json::to_value(screen_for(
                                &format!("h{}", fixture.open_count),
                                "fresh",
                                None,
                            ))
                            .unwrap(),
                        )
                    } else {
                        ServerReply::Error("native session ended".into())
                    }
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalRead {
                    ..
                }) => {
                    if !fixture.read_failed {
                        fixture.read_failed = true;
                        return ServerReply::Error("native session ended".into());
                    }
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach {
                    handle,
                    ..
                }) => {
                    fixture.detaches.push(handle);
                    ServerReply::Data(Value::Null)
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, _receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        // The first read reports the session ended; the retry open is
        // authoritative, so the snapshot clears and stays cleared.
        wait_for_snapshot_default(&view, &shared);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            shared.lock().unwrap().open_count,
            2,
            "ended view must not loop opens"
        );
        shared.lock().unwrap().restorable = true;
        drop(view);
        let (updates, _receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        wait_for_handle(&view, "h3");
        drop(view);
    }

    #[test]
    fn transient_open_failures_are_paced() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    retry,
                    ..
                }) => {
                    fixture.open_count += 1;
                    fixture.opens.push((retry, Instant::now()));
                    if fixture.open_count <= 3 {
                        ServerReply::Error("the daemon disconnected".into())
                    } else {
                        ServerReply::Data(
                            serde_json::to_value(screen_for("h4", "fresh", None)).unwrap(),
                        )
                    }
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, _receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        wait_for_handle(&view, "h4");
        let opens = shared.lock().unwrap().opens.clone();
        assert_eq!(opens.len(), 4);
        assert!(opens.iter().all(|(retry, _)| !retry));
        for pair in opens.windows(2) {
            assert!(
                pair[1].1.duration_since(pair[0].1) >= Duration::from_millis(150),
                "open attempts must be paced"
            );
        }
        drop(view);
    }

    #[test]
    fn unclassified_open_error_stays_visible_until_explicit_retry() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    ..
                }) => {
                    fixture.open_count += 1;
                    if fixture.open_count == 1 {
                        ServerReply::Error("terminal backend rejected attachment".into())
                    } else {
                        ServerReply::Data(
                            serde_json::to_value(screen_for("h2", "fresh", None)).unwrap(),
                        )
                    }
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, _receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let snapshot = view.state.lock().unwrap().clone();
            if snapshot.error.as_deref() == Some("terminal backend rejected attachment") {
                assert!(snapshot.screen.is_none());
                break;
            }
            assert!(Instant::now() < deadline, "open error was not published");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(shared.lock().unwrap().open_count, 1);
        assert_eq!(
            view.state.lock().unwrap().error.as_deref(),
            Some("terminal backend rejected attachment")
        );

        view.send(Command::Retry).unwrap();
        wait_for_handle(&view, "h2");
        assert_eq!(shared.lock().unwrap().open_count, 2);
        drop(view);
    }

    #[test]
    fn repeated_disconnected_screens_stay_empty_and_paced_then_healthy() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture::default()));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    retry,
                    ..
                }) => {
                    fixture.open_count += 1;
                    fixture.opens.push((retry, Instant::now()));
                    if !fixture.restorable {
                        ServerReply::Data(
                            serde_json::to_value(screen_for(
                                &format!("h{}", fixture.open_count),
                                "stale",
                                Some("native terminal disconnected; retry attachment: Input/output error (os error 5)".into()),
                            ))
                            .unwrap(),
                        )
                    } else {
                        ServerReply::Data(
                            serde_json::to_value(screen_for(
                                &format!("h{}", fixture.open_count),
                                "fresh",
                                None,
                            ))
                            .unwrap(),
                        )
                    }
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    handle,
                    sequence,
                    input,
                    ..
                }) => {
                    fixture.inputs.push((handle, sequence, input_label(&input)));
                    ServerReply::Data(Value::Null)
                }
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalDetach {
                    handle,
                    ..
                }) => {
                    fixture.detaches.push(handle);
                    ServerReply::Data(Value::Null)
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let (updates, receiver) = super::update_channel(256);
        let view = fixture_view(&directory, updates);
        view.send(Command::Input(Input::Paste {
            text: "early".into(),
        }))
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if shared.lock().unwrap().detaches.contains(&"h3".to_string()) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "disconnected opens did not continue"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(is_blank(&view));
        assert!(
            shared.lock().unwrap().inputs.is_empty(),
            "no input may reach a disconnected handle"
        );
        shared.lock().unwrap().restorable = true;
        wait_for_handle(&view, "h4");
        let fixture = shared.lock().unwrap();
        assert!(fixture.detaches.contains(&"h1".to_string()));
        assert!(fixture.detaches.contains(&"h2".to_string()));
        assert!(fixture.detaches.contains(&"h3".to_string()));
        for pair in fixture.opens.windows(2) {
            assert!(
                pair[1].1.duration_since(pair[0].1) >= Duration::from_millis(150),
                "disconnected opens must be paced"
            );
        }
        drop(fixture);
        assert_eq!(rejected_labels(&receiver), vec!["early"]);
        view.send(Command::Input(Input::Paste {
            text: "fresh".into(),
        }))
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = {
                let fixture = shared.lock().unwrap();
                fixture
                    .inputs
                    .iter()
                    .any(|(handle, seq, text)| handle == "h4" && *seq == 1 && text == "fresh")
            };
            if done {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "fresh input not delivered after recovery"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(view);
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let done = shared.lock().unwrap().detaches.contains(&"h4".to_string());
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "stop must detach promptly");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn screen(text: &str) -> Screen {
        Screen {
            handle: "view".into(),
            revision: 1,
            columns: 80,
            rows: 24,
            cursor: Some((0, 0)),
            error: None,
            cells: vec![crate::lean::terminal::Cell {
                x: 0,
                y: 0,
                text: text.into(),
                width: 2,
                foreground: Some([255, 0, 0]),
                background: None,
                modifiers: 16,
            }],
        }
    }
    #[test]
    fn native_focus_routes_control_c_escape_and_paste_before_global_shortcuts() {
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        app.navigation
            .update_presentation(|presentation| presentation.native_input = true);
        let (commands, received) = mpsc::sync_channel(8);
        app.native_views.insert(
            (app.active_conversation_key(), "orchestrator".into()),
            View {
                state: Arc::new(std::sync::Mutex::new(Snapshot::default())),
                commands,
                stop: Arc::new(AtomicBool::new(false)),
                dimensions: (80, 24),
                identity: "waiting:".into(),
            },
        );
        app.input.insert_str("background draft");
        let details = Details::new("orchestrator".into());
        app.details = Some(details);
        assert!(app.key(event::KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL
        )));
        assert!(app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.details.is_some());
        app.paste("native input");
        assert!(
            matches!(received.try_recv().unwrap(), Command::Input(Input::Key { event }) if event.code == KeyCode::Char('c'))
        );
        assert!(
            matches!(received.try_recv().unwrap(), Command::Input(Input::Key { event }) if event.code == KeyCode::Esc)
        );
        assert!(
            matches!(received.try_recv().unwrap(), Command::Input(Input::Paste { text }) if text == "native input")
        );
        assert_eq!(app.input.text, "background draft");
        assert!(app.key(event::KeyEvent::new(
            KeyCode::Char(']'),
            KeyModifiers::CONTROL
        )));
        assert!(!app.navigation.presentation().native_input);
        assert!(!app.key(event::KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL
        )));
    }
    #[test]
    fn unconfirmed_native_text_is_recovered_without_overwriting_other_drafts() {
        let mut app = App::test_app();
        let current = app.active_conversation_key();
        let another = app.conversation_key("another");
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        app.navigation
            .update_presentation(|presentation| presentation.native_input = true);
        app.input.insert_str("main draft");
        let mut details = Details::new("orchestrator".into());
        details.bind(app.active_conversation_key());
        details.drafts = app.agent_drafts.clone();
        details.native_focus = true;
        app.details = Some(details);
        {
            let mut drafts = app.agent_drafts.borrow_mut();
            drafts
                .entry((current.clone(), "orchestrator".into()))
                .or_default()
                .input
                .insert_str("existing ");
            let unrelated = drafts
                .entry((current.clone(), "worker:task".into()))
                .or_default();
            unrelated.input.insert_str("keep this draft");
            unrelated.error = Some("existing draft error".into());
            drafts
                .entry((another.clone(), "orchestrator".into()))
                .or_default()
                .input
                .insert_str("background existing ");
        }

        app.apply_update(Update::NativeInputRejected {
            conversation: current.clone(),
            role: "orchestrator".into(),
            input: Input::Paste {
                text: "👩‍💻".into()
            },
            error: "the daemon disconnected".into(),
        });
        app.apply_update(Update::NativeInputRejected {
            conversation: another.clone(),
            role: "orchestrator".into(),
            input: Input::Key {
                event: event::KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            },
            error: "the daemon disconnected".into(),
        });

        {
            let drafts = app.agent_drafts.borrow();
            let draft = &drafts[&(current.clone(), "orchestrator".into())];
            assert_eq!(draft.input.text, "existing 👩‍💻");
            assert!(draft.error.is_none());
            assert_eq!(
                drafts[&(another.clone(), "orchestrator".into())].input.text,
                "background existing x"
            );
            assert_eq!(
                drafts[&(current.clone(), "worker:task".into())].input.text,
                "keep this draft"
            );
            assert_eq!(
                drafts[&(current.clone(), "worker:task".into())]
                    .error
                    .as_deref(),
                Some("existing draft error")
            );
        }
        assert_eq!(app.input.text, "main draft");
        assert!(app.notice.is_none());
        assert!(app.details.as_ref().unwrap().native_focus);
        assert!(!app.details.as_ref().unwrap().editing);
        assert!(app.navigation.presentation().native_input);
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
        assert_eq!(app.navigation.target, WorkbenchTarget::Session);

        // Editing and a modal remain exactly as they were when a background
        // rejection arrives; recovery never takes over the active composer.
        app.details.as_mut().unwrap().editing = true;
        app.help = Some(Help::Chat);
        app.apply_update(Update::NativeInputRejected {
            conversation: another.clone(),
            role: "orchestrator".into(),
            input: Input::Paste {
                text: " 👩‍💻".into()
            },
            error: "another failure".into(),
        });
        assert!(app.details.as_ref().unwrap().editing);
        assert!(app.help.is_some());
        assert!(app.notice.is_none());
        assert_eq!(
            app.agent_drafts.borrow()[&(another.clone(), "orchestrator".into())]
                .input
                .text,
            "background existing x 👩‍💻"
        );

        // Non-text and empty failures must not even allocate a draft.
        app.help = None;
        for input in [
            Input::Scroll { lines: 2 },
            Input::Mouse {
                event: event::MouseEvent {
                    kind: event::MouseEventKind::ScrollDown,
                    column: 0,
                    row: 0,
                    modifiers: KeyModifiers::NONE,
                },
            },
            Input::Key {
                event: event::KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            },
            Input::Key {
                event: event::KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            },
            Input::Paste {
                text: String::new(),
            },
        ] {
            app.apply_update(Update::NativeInputRejected {
                conversation: current.clone(),
                role: "no-text".into(),
                input,
                error: "not ready".into(),
            });
        }
        assert!(
            !app.agent_drafts
                .borrow()
                .contains_key(&(current, "no-text".into()))
        );
        assert!(app.notice.is_none());
    }

    #[test]
    fn immediate_native_queue_failure_recovers_text_without_taking_over_composer() {
        let mut app = App::test_app();
        let current = app.active_conversation_key();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        app.navigation
            .update_presentation(|presentation| presentation.native_input = true);
        app.input.insert_str("main draft");
        app.notice = Some("existing notice".into());
        let mut details = Details::new("orchestrator".into());
        details.bind(current.clone());
        details.drafts = app.agent_drafts.clone();
        details.native_focus = true;
        app.details = Some(details);
        app.agent_drafts
            .borrow_mut()
            .entry((current.clone(), "orchestrator".into()))
            .or_default()
            .input
            .insert_str("existing ");
        app.agent_drafts
            .borrow_mut()
            .entry((current.clone(), "orchestrator".into()))
            .or_default()
            .error = Some("existing draft error".into());
        let received = app.bind_native_input_for_test();
        drop(received);
        assert!(app.native_focused());

        app.native_send(Input::Key {
            event: event::KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::NONE),
        });
        app.native_send(Input::Paste {
            text: "👩‍💻".into()
        });

        let drafts = app.agent_drafts.borrow();
        let draft = &drafts[&(current.clone(), "orchestrator".into())];
        assert_eq!(draft.input.text, "existing Q👩‍💻");
        assert_eq!(draft.error.as_deref(), Some("existing draft error"));
        drop(drafts);
        assert_eq!(app.input.text, "main draft");
        assert_eq!(app.notice.as_deref(), Some("existing notice"));
        assert!(app.native_focused());
        assert!(app.details.as_ref().unwrap().native_focus);
        assert!(!app.details.as_ref().unwrap().editing);

        // Ctrl+] still owns the explicit exit path after a rejected input.
        app.key(event::KeyEvent::new(
            KeyCode::Char(']'),
            KeyModifiers::CONTROL,
        ));
        assert!(!app.native_focused());
        assert!(!app.navigation.presentation().native_input);
        assert!(!app.details.as_ref().unwrap().native_focus);
    }
    #[test]
    fn text_rejected_by_a_resumed_round_is_kept_for_the_role_the_composer_addresses() {
        let mut app = App::test_app();
        let current = app.active_conversation_key();
        app.apply_update(Update::NativeInputRejected {
            conversation: current.clone(),
            role: "worker:task#r2".into(),
            input: Input::Paste {
                text: "round text".into(),
            },
            error: "the daemon disconnected".into(),
        });
        let drafts = app.agent_drafts.borrow();
        assert_eq!(drafts.len(), 1);
        assert_eq!(
            drafts[&(current, "worker:task".into())].input.text,
            "round text"
        );
        assert!(app.notice.is_none());
    }

    fn planning_session(attempt: &str, session: Option<&str>) -> SessionInfo {
        SessionInfo {
            turn_id: format!("turn-{attempt}"),
            plan_id: None,
            role: format!("planning-analysis:{attempt}"),
            provider: "codex".into(),
            profile: None,
            switched_to: None,
            session_id: session.map(str::to_owned),
            status: "running".into(),
            error: None,
            upto_message: 0,
            started_ms: 1,
            finished_ms: None,
            pid: None,
        }
    }

    fn planning_run(attempt: &str, round: u64) -> Value {
        json!({
            "round": round, "_run": format!("turn-{attempt}"),
            "turns": [{"turn_id": format!("turn-{attempt}"),
                "role": format!("planning-analysis:{attempt}"), "session_id": "displayed"}],
        })
    }

    #[test]
    fn planning_terminal_requests_use_the_displayed_runs_exact_role() {
        const FAMILY: &str = "planning-analysis";
        let directory = tempdir();
        let listener = UnixListener::bind(socket(directory.path())).unwrap();
        let requested = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorded = requested.clone();
        spawn(move || {
            serve_socket(listener, Arc::default(), move |_, request| match request {
                Request::Terminal(TerminalRequest::TerminalOpen { role, .. }) => {
                    recorded.lock().unwrap().push(role);
                    ServerReply::Data(to_value(screen_for("h", "x", None)).unwrap())
                }
                _ => ServerReply::Data(Value::Null),
            });
        });
        let wait_for = |role: &str| {
            let deadline = Instant::now() + Duration::from_secs(120);
            while !requested.lock().unwrap().iter().any(|seen| seen == role) {
                assert!(Instant::now() < deadline, "{role} was not requested");
                sleep(Duration::from_millis(5));
            }
        };
        let (mut app, _updates) = App::test_app_with_client(Client::at(directory.path()));
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent(FAMILY.into());
        let mut details = Details::new(FAMILY.into());
        details.native_areas[0] = Rect::new(1, 1, 40, 10);
        app.details = Some(details);

        app.sync_native_views();
        assert!(app.native_views.is_empty(), "nothing has run yet");
        assert_eq!(app.workbench_terminal_view_role(), FAMILY);

        // The sessions and the loaded details still know only the older attempt.
        app.workbench_sessions = vec![planning_session("a", Some("cli-a"))];
        app.details.as_mut().unwrap().task = Some(planning_run("a", 0));
        app.view
            .apply(&json!({"seq":1,"turn_id":"turn-b","kind":"turn_queued",
            "payload":{"role":"planning-analysis:b","provider":"codex"}}));
        app.sync_native_views();
        wait_for("planning-analysis:b");
        let live = (
            app.active_conversation_key(),
            "planning-analysis:b".to_owned(),
        );
        assert_eq!(app.native_views.len(), 1);
        assert_eq!(app.native_views[&live].identity, "waiting:");
        assert_eq!(app.workbench_terminal_owner(), FAMILY);
        app.workbench_sessions
            .push(planning_session("b", Some("cli-b")));
        app.sync_native_views();
        assert_eq!(app.native_views[&live].identity, "cli-b:run:0");

        // An older run is read-only until it is resumed, and while it loads.
        let details = app.details.as_mut().unwrap();
        details.selected_round = Some(0);
        details.task = None;
        app.sync_native_views();
        assert!(app.native_views.is_empty());
        app.details.as_mut().unwrap().resume_round = true;
        app.sync_native_views();
        assert!(app.native_views.is_empty());
        app.details.as_mut().unwrap().task = Some(planning_run("a", 0));
        app.details.as_mut().unwrap().resume_round = false;
        app.sync_native_views();
        assert!(app.native_views.is_empty());
        app.key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::NONE));
        app.sync_native_views();
        wait_for("planning-analysis:a");
        let older = (
            app.active_conversation_key(),
            "planning-analysis:a".to_owned(),
        );
        assert_eq!(app.native_views.len(), 1);
        assert_eq!(app.native_views[&older].identity, "run:turn-a");
        assert!(
            requested
                .lock()
                .unwrap()
                .iter()
                .all(|role| role != FAMILY && !role.contains("#r"))
        );
    }

    #[test]
    fn text_rejected_by_a_planning_attempt_appears_in_the_family_composer() {
        let mut app = App::test_app();
        app.navigation.screen = crate::lean::tui::Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent("planning-analysis".into());
        let mut details = Details::new("planning-analysis".into());
        details.bind(app.active_conversation_key());
        details.drafts = app.agent_drafts.clone();
        details.editing = true;
        app.details = Some(details);
        app.navigation.focus = NavigationFocus::Composer;
        app.apply_update(Update::NativeInputRejected {
            conversation: app.active_conversation_key(),
            role: "planning-analysis:a".into(),
            input: Input::Paste {
                text: "held 👩‍💻 e\u{301}".into(),
            },
            error: "the daemon disconnected".into(),
        });
        let key = app.details.as_ref().unwrap().composer_key();
        assert_eq!(key.1, "planning-analysis");
        assert_eq!(
            app.agent_drafts.borrow()[&key].input.text,
            "held 👩‍💻 e\u{301}"
        );
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = &terminal.backend().buffer().content;
        assert!(cells.iter().any(|cell| cell.symbol() == "👩‍💻"));
    }

    /// Runs the frontend's own cycle (updates, attachments, frame) until `done`.
    fn pump_app(
        app: &mut App,
        receiver: &super::UpdateReceiver,
        terminal: &mut Terminal<TestBackend>,
        label: &str,
        mut done: impl FnMut(&App, &str) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            while let Ok(update) = receiver.try_recv() {
                app.apply_update(update);
            }
            app.sync_native_views();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(app.notice.is_none(), "{label}: {:?}", app.notice);
            assert!(!text.contains("disconnected"), "{label}: {text}");
            assert!(!text.contains("detached"), "{label}: {text}");
            assert!(!text.contains("could not be confirmed"), "{label}: {text}");
            if done(app, &text) {
                return;
            }
            assert!(Instant::now() < deadline, "{label}: {text}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn app_reattaches_silently_and_keeps_unconfirmed_text_for_the_explicit_composer() {
        let directory = crate::test_resources::tempdir();
        let listener =
            std::os::unix::net::UnixListener::bind(crate::lean::daemon::socket(directory.path()))
                .unwrap();
        let shared = Arc::new(Mutex::new(SocketFixture {
            restorable: true,
            ..SocketFixture::default()
        }));
        let server_shared = shared.clone();
        std::thread::spawn(move || {
            serve_socket(listener, server_shared, |fixture, request| match request {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
                    ..
                }) if fixture.restorable => {
                    fixture.open_count += 1;
                    ServerReply::Data(
                        serde_json::to_value(screen_for(
                            &format!("h{}", fixture.open_count),
                            "漢",
                            None,
                        ))
                        .unwrap(),
                    )
                }
                Request::Terminal(
                    crate::lean::daemon::TerminalRequest::TerminalOpen { .. }
                    | crate::lean::daemon::TerminalRequest::TerminalRead { .. },
                ) if !fixture.restorable => ServerReply::Error("native session ended".into()),
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    handle,
                    sequence,
                    input,
                    ..
                }) => {
                    let stale = matches!(handle.as_str(), "h1" | "h2" | "h3");
                    fixture.inputs.push((handle, sequence, input_label(&input)));
                    if stale {
                        ServerReply::Error("unknown or detached terminal handle".into())
                    } else {
                        ServerReply::Data(Value::Null)
                    }
                }
                _ => ServerReply::Data(Value::Null),
            });
        });

        let (mut app, receiver) = App::test_app_with_client(Client::at(directory.path()));
        let conversation = app.active_conversation_key();
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        app.input.insert_str("main draft");
        app.open_details("orchestrator".into());
        app.navigation.update_presentation(|presentation| {
            presentation.tab = WorkbenchTab::Pty;
            presentation.native_input = true;
        });
        app.navigation.focus = NavigationFocus::WorkbenchTerminal;
        let attached = |handle: &'static str| {
            move |app: &App, text: &str| {
                text.contains('漢')
                    && app
                        .details
                        .as_ref()
                        .and_then(|details| details.native.get("orchestrator"))
                        .and_then(|snapshot| snapshot.screen.as_ref())
                        .is_some_and(|screen| screen.handle == handle)
            }
        };
        let still_native = |app: &App| {
            assert!(app.native_focused());
            assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchTerminal);
            assert!(!app.details.as_ref().unwrap().editing);
            assert_eq!(app.input.text, "main draft");
        };
        pump_app(&mut app, &receiver, &mut terminal, "attach", attached("h1"));

        // Scrolling and the mouse on a stale handle heal without a trace.
        app.native_send(Input::Scroll { lines: 2 });
        pump_app(&mut app, &receiver, &mut terminal, "scroll", attached("h2"));
        app.native_send(Input::Mouse {
            event: event::MouseEvent {
                kind: event::MouseEventKind::ScrollDown,
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            },
        });
        pump_app(&mut app, &receiver, &mut terminal, "mouse", attached("h3"));
        still_native(&app);
        assert!(app.agent_drafts.borrow().is_empty());

        // Unconfirmed text is kept, and the replacement never receives it.
        app.native_send(Input::Paste {
            text: "held 👩‍💻".into(),
        });
        pump_app(&mut app, &receiver, &mut terminal, "text", attached("h4"));
        still_native(&app);
        let key = (conversation, "orchestrator".to_owned());
        {
            let drafts = app.agent_drafts.borrow();
            assert_eq!(drafts.len(), 1);
            assert_eq!(drafts[&key].input.text, "held 👩‍💻");
            assert!(drafts[&key].error.is_none());
        }
        app.native_send(Input::Paste {
            text: "after".into(),
        });
        let inputs = shared.clone();
        pump_app(&mut app, &receiver, &mut terminal, "after", move |_, _| {
            inputs
                .lock()
                .unwrap()
                .inputs
                .contains(&("h4".into(), 1, "after".into()))
        });
        assert!(
            shared
                .lock()
                .unwrap()
                .inputs
                .iter()
                .all(|(handle, _, text)| handle == "h3" || !text.contains("held"))
        );

        // A session that really ended leaves an empty, error-free placeholder.
        shared.lock().unwrap().restorable = false;
        pump_app(&mut app, &receiver, &mut terminal, "end", |_, text| {
            text.contains("this session has ended") && !text.contains('漢')
        });
        still_native(&app);

        // Only the explicit composer shows the recovered text.
        app.key(event::KeyEvent::new(
            KeyCode::Char(']'),
            KeyModifiers::CONTROL,
        ));
        assert!(!app.native_focused());
        app.key(event::KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert!(app.details.as_ref().unwrap().editing);
        assert_eq!(app.details.as_ref().unwrap().composer_key(), key);
        pump_app(&mut app, &receiver, &mut terminal, "composer", |_, text| {
            text.contains("held")
        });
        assert_eq!(app.input.text, "main draft");
    }

    #[test]
    fn native_cells_keep_graphemes_bounds_and_no_color_modifiers() {
        let mut terminal = Terminal::new(TestBackend::new(8, 4)).unwrap();
        terminal
            .draw(|frame| {
                render(frame, Rect::new(1, 1, 4, 2), &screen("👩‍💻"), true);
                without_color(frame.buffer_mut());
            })
            .unwrap();
        let cell = &terminal.backend().buffer()[(1, 1)];
        assert_eq!(cell.symbol(), "👩‍💻");
        assert_eq!(cell.fg, Color::Reset);
        assert!(cell.modifier.contains(Modifier::REVERSED));
        terminal
            .draw(|frame| render(frame, Rect::new(1, 1, 1, 1), &screen("👩‍💻"), true))
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(1, 1)].symbol(), " ");
    }
    #[test]
    fn overview_shows_one_terminal_and_old_rounds_resume_on_request() {
        let mut details = Details::new("worker:t1".into());
        let view = crate::lean::tui::view::View::default();
        {
            details.native.insert(
                "worker:t1".into(),
                Snapshot {
                    absent: None,
                    screen: Some(screen("native-marker")),
                    error: None,
                },
            );
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| details.draw(frame, &view)).unwrap();
        // One agent per tab: the worker's terminal takes the whole panel.
        assert!(details.native_areas[0].width >= 70);
        // An earlier round has no terminal until the user asks for it.
        details.selected_round = Some(1);
        details.native.clear();
        terminal.draw(|frame| details.draw(frame, &view)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(!text.contains("native-marker"));
        assert!(text.contains("L resume this session"));
    }
}
