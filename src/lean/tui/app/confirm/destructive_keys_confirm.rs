use super::*;
use crate::lean::daemon::{Client, socket};
use crate::lean::tui::config::ConfigEditor;
use crate::lean::tui::decision_queue::PromptFocus;
use crate::lean::tui::input_owner::{InputKind, InputOwner, Mode};
use crate::lean::tui::view::Comment;
use crate::lean::tui::{Kind, WorkbenchTab};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, from_str, from_value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

fn press(app: &mut App, code: KeyCode) -> bool {
    app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn control(app: &mut App, ch: char) -> bool {
    app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
}

fn daemon_app() -> (App, Receiver<Value>, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(directory.path())).unwrap();
    let (sent, requests) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = from_str(&line).unwrap();
            let _ = sent.send(request["request"].clone());
            let _ = stream.write_all(b"{\"data\":null,\"error\":null}\n");
        }
    });
    let (mut app, _) = App::test_app_with_client(Client::at(directory.path()));
    app.conversation = "c1".into();
    (app, requests, directory)
}

fn nothing_sent(requests: &Receiver<Value>) {
    assert!(
        requests.recv_timeout(Duration::from_millis(200)).is_err(),
        "no request may be sent"
    );
}

fn one_sent(requests: &Receiver<Value>) -> Value {
    let request = requests.recv_timeout(Duration::from_secs(120)).unwrap();
    nothing_sent(requests);
    request
}

fn asks(app: &App, action: &ConfirmAction) {
    assert_eq!(app.confirm.as_ref().map(|c| &c.action), Some(action));
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Confirm);
    assert_eq!(app.input_owner(InputKind::Paste), InputOwner::Confirm);
    assert_eq!(app.input_owner(InputKind::Mouse), InputOwner::Confirm);
    assert_eq!(app.mode(), Mode::Navigation);
}

fn swallows_and_dismisses(app: &mut App, open: impl Fn(&mut App), requests: &Receiver<Value>) {
    for dismiss in [KeyCode::Char('n'), KeyCode::Esc] {
        open(app);
        let action = app.confirm.as_ref().unwrap().action.clone();
        let (input, navigation) = (app.input.text.clone(), app.navigation.clone());
        let overlays = (app.plan_view.is_some(), app.picker.is_some());
        for code in [
            KeyCode::Enter,
            KeyCode::Char('q'),
            KeyCode::Char('x'),
            KeyCode::Char('Y'),
            KeyCode::Tab,
            KeyCode::F(1),
        ] {
            assert!(press(app, code));
        }
        for ch in ['y', 'x', 'p', 'o'] {
            assert!(control(app, ch));
        }
        app.paste("pasted");
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::ScrollDown,
        ] {
            app.mouse(MouseEvent {
                kind,
                column: 1,
                row: 0,
                modifiers: KeyModifiers::NONE,
            });
        }
        asks(app, &action);
        assert!(app.help.is_none());
        assert!(press(app, dismiss));
        assert!(app.confirm.is_none());
        assert_eq!(app.input.text, input);
        assert_eq!(app.navigation, navigation);
        assert_eq!((app.plan_view.is_some(), app.picker.is_some()), overlays);
        nothing_sent(requests);
    }
}

#[test]
fn cancel_work_from_key_and_palette() {
    let (mut app, requests, _directory) = daemon_app();
    app.view.paused = true;
    app.input = InputBuffer::with_text("draft");
    let key = |app: &mut App| {
        press(app, KeyCode::Char('X'));
    };
    let palette = |app: &mut App| {
        press(app, KeyCode::Char(':'));
        for ch in "cancel".chars() {
            press(app, KeyCode::Char(ch));
        }
        press(app, KeyCode::Enter);
    };
    for open in [key, palette] {
        swallows_and_dismisses(&mut app, open, &requests);
        open(&mut app);
        asks(&app, &ConfirmAction::CancelWork);
        nothing_sent(&requests);
        assert!(press(&mut app, KeyCode::Char('y')));
        assert_eq!(one_sent(&requests)["op"], "cancel");
        assert!(app.confirm.is_none());
    }
}

fn with_plan_comment(app: &mut App) {
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [{"id": "t1", "title": "Parser", "change_kind": "code"}]}
    }));
    app.view.comments.insert(
        7,
        Comment {
            id: 7,
            plan_id: Some("p1".into()),
            target: "plan:p1".into(),
            text: "note".into(),
            status: "draft".into(),
        },
    );
}

#[test]
fn delete_comment_from_plan_view() {
    let (mut app, requests, _directory) = daemon_app();
    with_plan_comment(&mut app);
    app.run_workflow(Command::Plan);
    assert!(app.plan_view.is_some());
    let open = |app: &mut App| {
        press(app, KeyCode::Char('d'));
    };
    swallows_and_dismisses(&mut app, open, &requests);
    open(&mut app);
    asks(&app, &ConfirmAction::DeleteComment(7));
    press(&mut app, KeyCode::Char('y'));
    let request = one_sent(&requests);
    assert_eq!(request["status"], "deleted");
    assert_eq!(request["id"], 7);
    assert!(app.plan_view.is_some());
}

#[test]
fn delete_comment_is_gated_in_the_shared_action() {
    let (mut app, requests, _directory) = daemon_app();
    app.handle_plan_action(PlanAction::ToggleResolveComment {
        id: 3,
        next_status: "deleted".into(),
    });
    asks(&app, &ConfirmAction::DeleteComment(3));
    nothing_sent(&requests);
    press(&mut app, KeyCode::Char('n'));
    app.set_comment(3, "resolved");
    assert!(app.confirm.is_none());
    assert_eq!(one_sent(&requests)["status"], "resolved");
}

fn with_linked_tasks(app: &mut App) {
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [
            {"id": "t1", "title": "Parser", "change_kind": "code"},
            {"id": "t2", "title": "Flags", "change_kind": "code", "depends_on": ["t1"]}
        ]}
    }));
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
}

#[test]
fn unlink_from_keys_and_palette_but_linking_is_immediate() {
    let (mut app, requests, _directory) = daemon_app();
    with_linked_tasks(&mut app);
    press(&mut app, KeyCode::Char('l'));
    app.selected = "worker:t2".into();
    let unlink = ConfirmAction::UnlinkDependency {
        source: "t1".into(),
        target: "t2".into(),
    };
    let key = |app: &mut App| {
        press(app, KeyCode::Char('l'));
    };
    let enter = |app: &mut App| {
        press(app, KeyCode::Enter);
    };
    let palette = |app: &mut App| app.run_workflow(Command::LinkTask);
    for open in [key, enter, palette] {
        swallows_and_dismisses(&mut app, open, &requests);
        assert_eq!(app.graph_link_source.as_deref(), Some("t1"));
    }
    key(&mut app);
    asks(&app, &unlink);
    press(&mut app, KeyCode::Char('y'));
    let request = one_sent(&requests);
    assert_eq!(request["op"], "revise_plan");
    assert_eq!(request["revision"]["tasks"][0]["depends_on"], json!([]));
    assert!(app.graph_link_source.is_none());

    app.view.tasks[1].depends_on.clear();
    app.selected = "worker:t1".into();
    press(&mut app, KeyCode::Char('l'));
    app.selected = "worker:t2".into();
    press(&mut app, KeyCode::Char('l'));
    assert!(app.confirm.is_none());
    assert_eq!(one_sent(&requests)["op"], "revise_plan");
}

fn with_finished_tasks(app: &mut App) {
    with_linked_tasks(app);
    for (number, task) in app.view.tasks.iter_mut().enumerate() {
        task.status = "approved".into();
        task.uuid = Some(uuid::Uuid::from_u128(number as u128).to_string());
    }
    app.set_focus(Focus::Chat);
}

#[test]
fn a_message_that_sets_finished_work_back_waits_for_a_yes() {
    let (mut app, requests, _directory) = daemon_app();
    with_finished_tasks(&mut app);
    let asked = |finished, message| ConfirmAction::Reopen { finished, message };
    for (text, finished) in [("@t1 note", 2), ("@t2 note", 1), ("@all note", 2)] {
        let open = |app: &mut App| {
            app.input = InputBuffer::with_text(text);
            app.submit();
        };
        swallows_and_dismisses(&mut app, open, &requests);
        assert_eq!(app.input.text, text, "the draft stays");
        open(&mut app);
        asks(&app, &asked(finished, Outgoing::Chat));
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(one_sent(&requests)["text"], text);
        app.sending = false;
    }

    let mut details = crate::lean::tui::Details::new("worker:t1".into());
    details.bind(app.active_conversation_key());
    details.drafts = app.agent_drafts.clone();
    details.task = Some(json!({"id": app.view.tasks[0].uuid, "round": 1}));
    let draft = details.composer_key();
    app.details = Some(details);
    let drafts = app.agent_drafts.clone();
    drafts.borrow_mut().entry(draft).or_default().input = InputBuffer::with_text("note");
    app.submit_agent_message();
    asks(&app, &asked(2, Outgoing::Agent));
    nothing_sent(&requests);
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(one_sent(&requests)["message"]["text"], "note");
}

#[test]
fn a_message_that_sets_nothing_back_goes_out_at_once() {
    let (mut app, requests, _directory) = daemon_app();
    with_finished_tasks(&mut app);
    app.view.tasks[1].status = "working".into();
    for text in ["note", "@orchestrator note", "@t2 note"] {
        app.input = InputBuffer::with_text(text);
        app.submit();
        assert!(app.confirm.is_none(), "{text}");
        assert_eq!(one_sent(&requests)["text"], text);
        app.sending = false;
    }
}

#[test]
fn an_edge_removed_meanwhile_is_not_added_back() {
    let (mut app, requests, _directory) = daemon_app();
    with_linked_tasks(&mut app);
    press(&mut app, KeyCode::Char('l'));
    app.selected = "worker:t2".into();
    press(&mut app, KeyCode::Char('l'));
    app.view.tasks[1].depends_on.clear();
    press(&mut app, KeyCode::Char('y'));
    nothing_sent(&requests);
}

#[test]
fn switching_conversation_clears_the_modal() {
    let (mut app, requests, _directory) = daemon_app();
    app.run_workflow(Command::Cancel);
    app.open("c2".into());
    assert!(app.confirm.is_none());
    app.run_workflow(Command::Cancel);
    app.open("c1".into());
    assert!(app.confirm.is_none());
    press(&mut app, KeyCode::Char('y'));
    while let Ok(request) = requests.recv_timeout(Duration::from_millis(200)) {
        assert_ne!(request["op"], "cancel");
    }
}

#[test]
fn a_decision_arriving_waits_behind_the_modal() {
    let (mut app, requests, _directory) = daemon_app();
    app.view.paused = true;
    app.run_workflow(Command::Cancel);
    app.prompt_focus = PromptFocus::Focused;
    app.picker = Some(Picker::new(Kind::Commands));
    asks(&app, &ConfirmAction::CancelWork);
    press(&mut app, KeyCode::Enter);
    nothing_sent(&requests);
}

fn typed(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch));
    }
}

fn with_question(app: &mut App) {
    app.view.workflow_phase = Some("interview".into());
    app.view.interview_question = Some((
        1,
        from_value(json!({
            "id": "scope", "context": "Scope.", "question": "Which scope?",
            "options": [
                {"label": "Small", "description": "Earlier delivery"},
                {"label": "Full", "description": "More complete"}
            ]
        }))
        .unwrap(),
    ));
    app.sync_interview();
}

fn config_editor() -> ConfigEditor {
    ConfigEditor::new(
        include_str!("../../../../../examples/antislop.toml"),
        "project.toml".into(),
    )
    .unwrap()
}

fn typed_answer(app: &mut App) {
    press(app, KeyCode::Down);
    press(app, KeyCode::Down);
    typed(app, "both");
    press(app, KeyCode::Esc);
}

fn send_chat(app: &mut App) {
    app.input = InputBuffer::with_text("sent");
    app.submit();
    assert!(app.sending && app.input.is_empty());
}

fn send_comment(app: &mut App) {
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "plan".into(),
        input: InputBuffer::with_text("remark"),
    });
    app.submit_comment();
    assert!(app.sending_comment && app.editor.is_none());
}

fn receive(app: &mut App, event: Value) {
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![event],
        idle: true,
        observer: false,
    });
}

#[test]
fn quit_ignores_a_typed_answer_once_its_question_is_resolved_elsewhere() {
    for switched_away in [false, true] {
        let mut app = App::test_app();
        receive(
            &mut app,
            json!({"seq": 1, "kind": "interview_question", "payload": {
                "id": "scope", "context": "Scope.", "question": "Which scope?",
                "options": [
                    {"label": "Small", "description": "Earlier delivery"},
                    {"label": "Full", "description": "More complete"}
                ]
            }}),
        );
        typed_answer(&mut app);
        assert_eq!(
            app.interview_forms[&app.active_conversation_key()]
                .input
                .text,
            "both"
        );
        receive(
            &mut app,
            json!({"seq": 2, "kind": "workflow", "payload": {"phase": "planning"}}),
        );
        assert!(app.view.interview_question.is_none());
        if switched_away {
            app.open("other".into());
        }
        app.set_focus(Focus::Graph);
        assert!(!press(&mut app, KeyCode::Char('q')), "{switched_away}");
        assert!(app.confirm.is_none());
    }
}

#[test]
fn quit_asks_when_anything_is_unsent() {
    let unsent: [fn(&mut App); 14] = [
        |app| app.input = InputBuffer::with_text("draft"),
        |app| {
            let other = app.conversation_key("other");
            app.agent_drafts
                .borrow_mut()
                .entry((other, "orchestrator".into()))
                .or_default()
                .input = InputBuffer::with_text("draft");
        },
        |app| {
            app.comment_drafts.insert("key".into(), "draft".into());
        },
        |app| {
            app.image_drafts
                .insert(app.conversation_key("other"), vec!["shot.png".into()]);
        },
        |app| {
            app.open("other".into());
            app.input = InputBuffer::with_text("draft");
            app.open("c1".into());
        },
        |app| {
            app.open("other".into());
            app.comment_drafts.insert("key".into(), "draft".into());
            app.open("c1".into());
        },
        |app| {
            with_question(app);
            typed_answer(app);
            assert_eq!(
                app.interview_forms[&app.active_conversation_key()]
                    .input
                    .text,
                "both"
            );
            assert!(!app.interview_visible());
        },
        |app| {
            app.config_editor = Some(config_editor());
            typed(app, "x");
            press(app, KeyCode::Esc);
            assert!(app.config_editor.as_ref().unwrap().is_dirty());
            assert_eq!(app.input_owner(InputKind::Key), InputOwner::Navigation);
        },
        |app| {
            app.config_editor = Some(config_editor());
            typed(app, "x");
            press(app, KeyCode::Esc);
            let draft = app.config_editor.take().unwrap();
            app.config_drafts.insert("other project".into(), draft);
        },
        send_chat,
        |app| {
            send_chat(app);
            app.open("other".into());
        },
        send_comment,
        |app| {
            send_comment(app);
            app.open("other".into());
        },
        |app| {
            with_question(app);
            typed_answer(app);
            app.open("other".into());
        },
    ];
    for (index, write) in unsent.into_iter().enumerate() {
        let (mut app, _requests, _directory) = daemon_app();
        write(&mut app);
        app.set_focus(Focus::Graph);
        assert!(press(&mut app, KeyCode::Char('q')), "case {index}");
        asks(&app, &ConfirmAction::Quit);
        assert!(press(&mut app, KeyCode::Char('n')));
        press(&mut app, KeyCode::Char('q'));
        assert!(!press(&mut app, KeyCode::Char('y')), "case {index}");
    }
}

#[test]
fn quit_ignores_a_sent_answer_and_an_unchanged_configuration() {
    let mut app = App::test_app();
    with_question(&mut app);
    let conversation = app.active_conversation_key();
    let form = app.interview_forms.get_mut(&conversation).unwrap();
    form.input = InputBuffer::with_text("delivered");
    form.sent = true;
    app.config_editor = Some(config_editor());
    press(&mut app, KeyCode::Esc);
    app.set_focus(Focus::Graph);
    assert!(!press(&mut app, KeyCode::Char('q')));
    assert!(app.confirm.is_none());
}

#[test]
fn quit_without_drafts_and_control_c_are_immediate() {
    let mut app = App::test_app();
    assert!(!press(&mut app, KeyCode::Char('q')));
    assert!(app.confirm.is_none());
    app.input = InputBuffer::with_text("draft");
    assert!(!control(&mut app, 'c'));
    assert!(app.confirm.is_none());
    app.ask_confirmation(ConfirmAction::Quit);
    assert!(!control(&mut app, 'c'));
}

#[test]
fn the_modal_fits_the_smallest_terminal() {
    for (width, height) in [(12, 5), (80, 24)] {
        for action in [
            ConfirmAction::CancelWork,
            ConfirmAction::DeleteComment(7),
            ConfirmAction::UnlinkDependency {
                source: "t1".into(),
                target: "t2".into(),
            },
            ConfirmAction::Reopen {
                finished: 12,
                message: Outgoing::Chat,
            },
            ConfirmAction::Quit,
        ] {
            let mut app = App::test_app();
            app.ask_confirmation(action.clone());
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| app.draw_with_theme(frame, &Theme::new(false, true)))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            let (question, effect) = action.question_and_effect();
            for word in question.split(' ') {
                assert!(text.contains(word), "{width}x{height} {word}: {text}");
            }
            assert!(text.contains("y yes n no") || text.contains("y confirm"));
            if width >= 80 {
                let mut words = effect.split(' ');
                assert!(words.all(|word| text.contains(word)), "{text}");
            }
        }
    }
}

#[test]
fn delete_comment_from_details() {
    let (mut app, requests, _directory) = daemon_app();
    with_plan_comment(&mut app);
    app.open_details("conversation".into());
    app.workbench_select_tab(WorkbenchTab::Conversation);
    let details = app.details.as_mut().unwrap();
    details.conversation_comments = vec![(0..1, 7)];
    details.selected_conversation_comment = Some(7);
    while requests.recv_timeout(Duration::from_millis(200)).is_ok() {}
    let open = |app: &mut App| {
        press(app, KeyCode::Char('d'));
    };
    swallows_and_dismisses(&mut app, open, &requests);
    open(&mut app);
    asks(&app, &ConfirmAction::DeleteComment(7));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(one_sent(&requests)["status"], "deleted");
}

#[test]
fn unlink_by_clicking_the_linked_task() {
    let (mut app, requests, _directory) = daemon_app();
    with_linked_tasks(&mut app);
    press(&mut app, KeyCode::Char('l'));
    let mut terminal = Terminal::new(TestBackend::new(160, 48)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let area = app.graph_area.expect("the graph is on screen");
    'search: for row in area.top()..area.bottom() {
        for column in area.left()..area.right() {
            app.graph_link_source = Some("t1".into());
            app.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
            if app.confirm.is_some() {
                break 'search;
            }
        }
    }
    asks(
        &app,
        &ConfirmAction::UnlinkDependency {
            source: "t1".into(),
            target: "t2".into(),
        },
    );
    nothing_sent(&requests);
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(one_sent(&requests)["op"], "revise_plan");
}

#[test]
fn a_deleted_conversation_leaves_nothing_to_confirm() {
    let mut app = App::test_app();
    let gone = app.conversation_key("gone");
    app.agent_drafts
        .borrow_mut()
        .entry((gone.clone(), "orchestrator".into()))
        .or_default()
        .input = InputBuffer::with_text("draft");
    app.image_drafts
        .insert(gone.clone(), vec!["shot.png".into()]);
    app.apply_conversation_deleted(gone, "project".into(), Ok(json!({})));
    assert!(!press(&mut app, KeyCode::Char('q')));
}

#[test]
fn a_narrow_unlink_question_names_both_long_ids() {
    for ascii in [false, true] {
        let mut app = App::test_app();
        app.ask_confirmation(ConfirmAction::UnlinkDependency {
            source: "parser-rewrite-alpha".into(),
            target: "command-flags-omega".into(),
        });
        let mut terminal = Terminal::new(TestBackend::new(12, 5)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &Theme::new(false, ascii)))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        for part in ["Unlink pa~ha", "from com~ga?", "y yes n no"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
}

#[test]
fn a_refused_removal_drops_the_link_source() {
    let (mut app, requests, _directory) = daemon_app();
    with_linked_tasks(&mut app);
    app.view.tasks[1].status = "approved".into();
    press(&mut app, KeyCode::Char('l'));
    app.selected = "worker:t2".into();
    press(&mut app, KeyCode::Char('l'));
    assert!(app.confirm.is_none());
    assert!(app.graph_link_source.is_none());
    nothing_sent(&requests);
}
