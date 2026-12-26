use super::work_units::WorkUnits;
use super::*;
use crate::id;
use crate::lean::daemon::{ConversationRequest, RequestEnvelope, socket};
use crate::lean::store::SessionInfo;
use crate::test_resources::{TestDir, tempdir};
use crate::transport::{read, write};
use serde_json::{from_value, json};
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{Receiver, channel};
use std::thread::spawn;

const FAMILY: &str = "planning-analysis";
const WAIT: Duration = Duration::from_secs(5);

fn role(attempt: &str) -> String {
    format!("{FAMILY}:{attempt}")
}

fn attempt_event(app: &mut App, attempt: &str, kind: &str) {
    app.view.apply(&json!({
        "seq": app.view.after + 1, "turn_id": format!("turn-{attempt}"), "kind": kind,
        "payload": {"role": role(attempt), "provider": "codex", "status": "failed"},
    }));
}

fn run(attempt: &str) -> Value {
    json!({
        "round": 0, "_run": format!("turn-{attempt}"),
        "turns": [{"turn_id": format!("turn-{attempt}"), "role": role(attempt)}],
    })
}

fn session(attempt: &str) -> SessionInfo {
    from_value(json!({
        "turn_id": format!("turn-{attempt}"), "role": role(attempt), "provider": "codex",
        "session_id": null, "status": "failed", "error": null, "upto_message": 0,
        "started_ms": 1, "finished_ms": 2, "pid": null,
    }))
    .unwrap()
}

fn editor(attempt: &str, text: &str) -> Editor {
    Editor {
        target: role(attempt),
        input: InputBuffer::with_text(text),
        diff_anchor: None,
    }
}

fn result(
    conversation: &ConversationKey,
    request_id: u64,
    editor: Editor,
    result: std::result::Result<(), String>,
) -> Update {
    Update::CommentResult {
        conversation: conversation.clone(),
        plan: None,
        operation_id: id(),
        generation: 0,
        request_id,
        editor,
        result,
    }
}

/// An app whose daemon records each request and refuses it.
fn refusing_app() -> (TestDir, App, UpdateReceiver, Receiver<Request>) {
    let directory = tempdir();
    let listener = UnixListener::bind(socket(directory.path())).unwrap();
    let (sender, requests) = channel();
    spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let Ok(Some(envelope)) = read::<RequestEnvelope>(&mut reader) else {
                continue;
            };
            let _ = sender.send(envelope.request);
            let _ = write(
                &mut stream,
                &json!({"data": null, "error": "refused by the daemon"}),
            );
        }
    });
    let (app, updates) = App::test_app_with_client(Client::at(directory.path()));
    (directory, app, updates, requests)
}

fn details_with_draft(app: &mut App, text: &str) -> (ConversationKey, String) {
    let mut details = Details::new(FAMILY.into());
    details.bind(app.active_conversation_key());
    details.drafts = app.agent_drafts.clone();
    let key = details.composer_key();
    app.agent_drafts
        .borrow_mut()
        .entry(key.clone())
        .or_default()
        .input = InputBuffer::with_text(text);
    app.details = Some(details);
    key
}

fn assert_comments_target(app: &mut App, attempt: Option<&str>, case: &str) {
    if attempt.is_some() && !app.view.agents.is_empty() {
        let work = WorkUnits::new(&app.view);
        let family_units: Vec<_> = work
            .units
            .iter()
            .filter(|unit| unit.card == FAMILY)
            .collect();
        assert_eq!(family_units.len(), 1, "{case}");
        let graph = Graph::new(&app.view);
        let family_nodes: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| node.visible && node.key == FAMILY)
            .collect();
        assert_eq!(family_nodes.len(), 1, "{case}");
    }
    for palette in [false, true] {
        app.editor = None;
        app.notice = None;
        app.selected = FAMILY.into();
        if palette {
            app.run(Command::Comment);
        } else {
            app.graph_key(key_press(KeyCode::Char('c')));
        }
        assert_eq!(
            app.editor.take().map(|editor| editor.target),
            attempt.map(role),
            "{case}, palette: {palette}"
        );
        assert_eq!(app.notice.is_none(), attempt.is_some(), "{case}");
    }
}

#[test]
fn graph_and_palette_comments_target_the_newest_planning_attempt() {
    let mut app = test_app();
    app.set_focus(Focus::Graph);
    assert_comments_target(&mut app, None, "no attempt");
    for (started, outdated_sessions) in [(false, false), (true, false), (true, true)] {
        let mut app = test_app();
        app.set_focus(Focus::Graph);
        attempt_event(&mut app, "a", "turn_queued");
        if started {
            attempt_event(&mut app, "a", "turn_started");
        }
        assert_comments_target(&mut app, Some("a"), "live");
        attempt_event(&mut app, "a", "turn_finished");
        assert_comments_target(&mut app, Some("a"), "failed");
        if outdated_sessions {
            app.workbench_sessions = vec![session("a")];
        }
        attempt_event(&mut app, "b", "turn_queued");
        assert_comments_target(&mut app, Some("b"), "queued retry");
        attempt_event(&mut app, "b", "turn_started");
        assert_comments_target(&mut app, Some("b"), "live retry");
        attempt_event(&mut app, "b", "turn_finished");
        assert_comments_target(&mut app, Some("b"), "failed retry");
    }
    app.workbench_sessions = vec![session("a"), session("b")];
    assert_comments_target(&mut app, Some("b"), "sessions only");
}

#[test]
fn a_details_comment_sends_the_displayed_run_and_its_exact_role() {
    let (_directory, mut app, _updates, requests) = refusing_app();
    attempt_event(&mut app, "b", "turn_queued");
    app.view.comments.insert(
        1,
        view::Comment {
            id: 1,
            plan_id: None,
            target: role("a"),
            text: "stored".into(),
            status: "open".into(),
        },
    );
    assert_eq!(app.view.comments_on(FAMILY).len(), 1);
    assert!(app.view.comments_on("planning-architecture").is_empty());
    let mut details = Details::new(FAMILY.into());
    details.selected_round = Some(0);
    app.details = Some(details);
    app.details_key(key_press(KeyCode::Char('c')));
    assert!(app.editor.is_none());
    assert!(app.notice.take().unwrap().contains("not loaded"));

    app.details.as_mut().unwrap().task = Some(run("a"));
    app.details_key(key_press(KeyCode::Char('c')));
    app.editor.as_mut().unwrap().input.insert_str("look here");
    app.submit_comment();
    let Request::Conversation(ConversationRequest::Comment { target, run, .. }) =
        requests.recv_timeout(WAIT).unwrap()
    else {
        panic!("expected a comment");
    };
    assert_eq!((target, run), (role("a"), Some("turn-a".into())));

    // A run is never sent with another attempt's address.
    app.sending_comment = false;
    app.editor = Some(editor("b", "for the retry"));
    app.submit_comment();
    let Request::Conversation(ConversationRequest::Comment { target, run, .. }) =
        requests.recv_timeout(WAIT).unwrap()
    else {
        panic!("expected a comment");
    };
    assert_eq!((target, run), (role("b"), None));
}

#[test]
fn specialist_comment_drafts_survive_a_retry_and_other_attempts_sends() {
    let mut app = test_app();
    app.view.plan = Some("p".into());
    app.selected = FAMILY.into();
    attempt_event(&mut app, "a", "turn_queued");
    app.run(Command::Comment);
    app.editor.as_mut().unwrap().input.insert_str("note 👩‍💻");
    app.editor_key(key_press(KeyCode::Esc));
    attempt_event(&mut app, "b", "turn_queued");
    app.run(Command::Comment);
    let restored = app.editor.take().unwrap();
    assert_eq!(restored.target, role("b"));
    assert_eq!(restored.input.text, "note 👩‍💻");

    let conversation = app.active_conversation_key();
    let finish = |app: &mut App, editor: Editor, reply| {
        app.sending_comment = true;
        let request = app.comment_request_id;
        app.apply_update(result(&conversation, request, editor, reply));
    };
    app.save_comment_draft(&role("b"), InputBuffer::with_text("different"));
    finish(&mut app, editor("a", "sent"), Ok(()));
    assert_eq!(app.get_comment_draft(&role("b")).text, "different");
    app.save_comment_draft(&role("b"), InputBuffer::with_text("sent"));
    finish(&mut app, editor("a", "sent"), Ok(()));
    assert!(app.get_comment_draft(&role("b")).is_empty());

    // A failed send and the open editor of a retry end up in the same slot.
    app.editor = Some(editor("b", "second"));
    finish(&mut app, editor("a", "first"), Err("offline".into()));
    app.editor_key(key_press(KeyCode::Esc));
    let both = app.get_comment_draft(&role("b"));
    assert_eq!(both.text, "first\n\nsecond");
    assert_eq!(both.cursor, both.text.len());
}

#[test]
fn background_specialist_drafts_follow_the_family() {
    for (reply, stored, expected) in [
        (Err("offline".to_owned()), None, "sent to a"),
        (
            Err("offline".to_owned()),
            Some("other"),
            "other\n\nsent to a",
        ),
        (Ok(()), Some("other"), "other"),
        (Ok(()), Some("sent to a"), ""),
    ] {
        let mut app = test_app();
        app.open("first".into());
        let first = app.active_conversation_key();
        app.sending_comment = true;
        app.comment_request_id = 7;
        app.editor = Some(Editor {
            target: "orchestrator".into(),
            input: InputBuffer::with_text("open editor"),
            diff_anchor: None,
        });
        if let Some(text) = stored {
            app.save_comment_draft(&role("b"), InputBuffer::with_text(text));
        }
        app.open("second".into());
        app.apply_update(result(&first, 7, editor("a", "sent to a"), reply));
        app.open("first".into());
        attempt_event(&mut app, "b", "turn_queued");
        app.selected = FAMILY.into();
        app.run(Command::Comment);
        let restored = app.editor.as_ref().unwrap();
        assert_eq!(restored.target, role("b"));
        assert_eq!(restored.input.text, expected);
    }
}

#[test]
fn direct_specialist_messages_use_an_exact_role_and_keep_a_refused_draft() {
    let (_directory, mut app, updates, requests) = refusing_app();
    let key = details_with_draft(&mut app, "please check 👩‍💻");
    app.submit_agent_message();
    assert!(app.notice.take().is_some());
    assert!(!app.agent_drafts.borrow()[&key].sending);
    assert_eq!(
        app.agent_drafts.borrow()[&key].input.text,
        "please check 👩‍💻"
    );

    for (attempt, loaded) in [("b", false), ("a", true)] {
        attempt_event(&mut app, "b", "turn_queued");
        if loaded {
            app.details.as_mut().unwrap().task = Some(run(attempt));
        }
        app.submit_agent_message();
        let Request::Conversation(ConversationRequest::SendToAgent { message }) =
            requests.recv_timeout(WAIT).unwrap()
        else {
            panic!("expected a direct message");
        };
        assert_eq!(message.recipient, role(attempt));
        assert_eq!(message.expected_run, Some(format!("turn-{attempt}")));
        app.apply_update(updates.recv_timeout(WAIT).unwrap());
        let drafts = app.agent_drafts.borrow();
        assert_eq!(drafts[&key].input.text, "please check 👩‍💻");
        assert!(
            drafts[&key]
                .error
                .as_ref()
                .unwrap()
                .contains("refused by the daemon")
        );
    }
}
