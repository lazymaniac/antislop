//! A start that has to move to a new session, against a daemon that then
//! refuses it or loses its reply.

use super::*;
use crate::lean::code_review::{CHECK_SCOPE_AGAIN, Choices, HOLDS_REVIEW, Scope};
use crate::lean::daemon::socket;
use crate::lean::tui::review::findings::Grouping;
use crate::lean::tui::review::{Failure, Kind, Started, Tab, daemon};
use crate::transport;
use serde_json::Value;
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use tempfile::TempDir;

/// What the daemon does with the start in the new session.
#[derive(Clone, Copy)]
enum Second {
    Refuses,
    Loses,
    /// As without Git, where only the session that previewed can start.
    ChecksAgain,
}

/// Serves one request per connection and reports each operation.
fn daemon_that(second: Second) -> (TempDir, Client, Receiver<String>) {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(state.path())).unwrap();
    let (seen, operations) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let request: Value = transport::read(&mut reader).unwrap().unwrap();
            let request = &request["request"];
            let _ = seen.send(request["op"].as_str().unwrap().to_owned());
            answer(reader.get_mut(), request, second);
        }
    });
    let client = Client::at(state.path());
    (state, client, operations)
}

fn answer(stream: &mut UnixStream, request: &Value, second: Second) {
    let new = request["conversation"] == "new";
    let reply = match request["op"].as_str().unwrap() {
        "identity" => json!({"data": {"capabilities": ["code_review_v1"]}}),
        "conversations" => json!({"data": [{"id": "old", "project": "/linked"}]}),
        "start" if request["project"] == "/linked" => json!({"data": {"id": "new"}}),
        "start_code_review" if !new => json!({"error": HOLDS_REVIEW}),
        "start_code_review" => match second {
            Second::Refuses => json!({"error": "no such commit"}),
            Second::Loses => return,
            Second::ChecksAgain => json!({"error": CHECK_SCOPE_AGAIN}),
        },
        _ => json!({"data": null}),
    };
    transport::write(stream, &reply).unwrap();
}

fn start(client: &Client) -> Result<Started, Failure> {
    let commit = "4f1c2ab".to_owned();
    let wanted = daemon::Start {
        scope: Scope::Project,
        commit,
        choices: Choices::for_scope(&Scope::Project),
    };
    daemon::start(client, "old", wanted)
}

#[test]
fn a_refusal_in_the_new_session_removes_that_session() {
    let (_state, client, operations) = daemon_that(Second::Refuses);
    let failure = start(&client).unwrap_err();
    assert_eq!(failure.reason, "no such commit");
    assert!(!failure.uncertain);
    assert_eq!(operations.try_iter().last().unwrap(), "delete_session");
}

#[test]
fn a_lost_reply_keeps_the_new_session_and_reads_it() {
    let (_state, client, operations) = daemon_that(Second::Loses);
    let started = start(&client).unwrap();
    assert_eq!(started.conversation, "new");
    assert_eq!(
        started.moved_to,
        Some("/linked".into()),
        "the session's own"
    );
    assert!(started.unsettled().is_some_and(|lost| lost.uncertain));
    let operations: Vec<String> = operations.try_iter().collect();
    assert!(!operations.contains(&"delete_session".to_owned()));
    assert_eq!(operations.last().unwrap(), "code_review");
}

#[test]
fn a_lost_reply_takes_the_user_to_the_new_session_with_the_scope() {
    let (_state, client, _operations) = daemon_that(Second::Loses);
    let started = start(&client).unwrap();
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "src");
    let origin = app.active_conversation_key();
    app.apply_review(origin, Reply::Started(Ok(started)));
    assert_eq!(app.conversation, "new");
    assert!(app.review_visible());
    assert_eq!(screen(&mut app).form.kind, Kind::Path);
    assert_eq!(screen(&mut app).form.text(Field::Path).text, "src");
    assert!(matches!(&screen(&mut app).check, ScopeCheck::Refused(lost) if lost.uncertain));
}

#[test]
fn a_new_session_that_has_to_check_itself_waits_for_a_new_enter() {
    let (_state, client, operations) = daemon_that(Second::ChecksAgain);
    let started = start(&client).unwrap();
    let operations: Vec<String> = operations.try_iter().collect();
    assert!(!operations.contains(&"delete_session".to_owned()));
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "src");
    app.key(key_press(KeyCode::Enter));
    let origin = app.active_conversation_key();
    app.apply_review(origin, Reply::Started(Ok(started)));
    assert_eq!(app.conversation, "new");
    assert_eq!(path(&mut app).0, "src");
    let ScopeCheck::Checking(request) = screen(&mut app).check else {
        panic!("the new session did not check the scope");
    };
    assert!(screen(&mut app).hint.is_some());
    let new = app.active_conversation_key();
    let result = Ok(preview());
    app.apply_review(new, Reply::Checked { request, result });
    // The Enter from before the move still counts as held.
    app.key(key_press(KeyCode::Enter));
    assert!(matches!(screen(&mut app).check, ScopeCheck::Checked(_)));
}

#[test]
fn a_started_review_replaces_the_scope_step() {
    let mut app = opened();
    started_reply(&mut app);
    assert!(!screen(&mut app).on_scope_step());
    assert_eq!(screen(&mut app).tab, Tab::Findings);
}

fn started_reply(app: &mut App) {
    let conversation = app.active_conversation_key();
    let started = Started {
        moved_to: None,
        conversation: conversation.conversation.clone(),
        review: Ok(Some(review_info("running", 0))),
        failed: None,
    };
    app.apply_review(conversation, Reply::Started(Ok(started)));
}

fn regroup_coverage(app: &mut App) -> Grouping {
    app.key(key_press(KeyCode::Char('2')));
    app.key(key_press(KeyCode::Char('g')));
    let grouping = screen(app).coverage.grouping;
    assert_ne!(grouping, Grouping::default());
    grouping
}

#[test]
fn a_new_review_started_from_an_old_one_opens_on_fresh_findings() {
    let mut app = opened();
    read(&mut app, Some(review_info("complete", 0)));
    regroup_coverage(&mut app);
    app.key(key_press(KeyCode::Char('n')));
    assert!(screen(&mut app).on_scope_step());

    started_reply(&mut app);
    assert!(!screen(&mut app).on_scope_step());
    assert_eq!(screen(&mut app).tab, Tab::Findings);
    assert_eq!(screen(&mut app).coverage.grouping, Grouping::default());
}

#[test]
fn a_late_start_reply_keeps_what_was_chosen_on_the_new_review() {
    let mut app = opened();
    // As a progress event reads it before the start replies.
    read(&mut app, Some(review_info("running", 0)));
    let grouping = regroup_coverage(&mut app);

    started_reply(&mut app);
    assert_eq!(screen(&mut app).tab, Tab::Coverage);
    assert_eq!(screen(&mut app).coverage.grouping, grouping);
}
