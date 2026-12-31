//! A review asked for in chat starts at once, with the settings named there.

use super::{common, shim_records, support};
use antislop::lean::daemon::{ControlRequest, ConversationRequest, HistoryRequest, Request};
use common::Daemon;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const ORCHESTRATOR: &str = r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.argv[-1]
def review(scope):
    return '```code_review\n' + json.dumps({'scope': scope, 'looks_for': 'both', 'reviewers': 2, 'note': 'The last commit.'}) + '\n```'
if 'start_code_review was refused' in prompt:
    answer = review({'commit': 'HEAD'})
else:
    answer = review({'paths': ['nowhere.rs']})
# Every new CLI process has its own thread, as the real one does.
thread = sys.argv[-2] if 'resume' in sys.argv else 'review-%d' % os.getppid()
print(json.dumps({'type': 'thread.started', 'thread_id': thread}))
print(json.dumps({'type': 'item.completed', 'item': {'type': 'agent_message', 'text': answer}}))
print(json.dumps({'type': 'turn.completed'}))
"#;

fn start_daemon(root: &Path, project: &Path) -> Daemon {
    let script = root.join("codex");
    fs::write(&script, ORCHESTRATOR).unwrap();
    support::install_task_protocol(&script);
    common::interactive(&script);
    let config = root.join("antislop.toml");
    fs::write(&config, common::fixture_config_toml(&script, None)).unwrap();
    Daemon::start(project, &config, &root.join("state"), None)
}

fn project(root: &Path) -> PathBuf {
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    fs::write(project.join("lib.rs"), "fn a() {}\n").unwrap();
    for arguments in [
        vec!["add", "."],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "commit",
            "-qm",
            "a",
        ],
    ] {
        common::git_output(&project, &arguments);
    }
    project
}

impl Daemon {
    fn ask(&self, request: ConversationRequest) -> Value {
        self.client.call(&Request::Conversation(request)).unwrap()
    }

    fn events(&self, conversation: &str) -> Vec<Value> {
        let request = HistoryRequest::Events {
            conversation: conversation.into(),
            after: 0,
            wait_ms: 0,
        };
        let reply = self.client.call(&Request::History(request)).unwrap();
        reply["events"].as_array().unwrap().clone()
    }

    /// Sends `text` and waits for the orchestrator's answer to it.
    fn send(&self, conversation: &str, text: &str) {
        let answers = || {
            let events = self.events(conversation);
            let answers = events.iter().filter(|event| {
                event["kind"] == "message" && event["payload"]["author"] == "orchestrator"
            });
            answers.count()
        };
        let before = answers();
        self.ask(ConversationRequest::Send {
            conversation: conversation.into(),
            operation_id: None,
            text: text.into(),
            to: None,
            images: vec![],
        });
        common::wait_until("no answer", || answers() > before);
        thread::sleep(Duration::from_millis(50));
    }
}

fn of_kind<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["kind"] == kind)
        .collect()
}

/// The refused scope went back to the agent within the turn that then started
/// the review. Returns what the event says of it.
fn started_after_a_refusal(daemon: &Daemon, root: &Path, conversation: &str) -> Value {
    let rejections = shim_records(root, ".rejections");
    let refused = rejections.last().expect("a refused scope");
    let reason = refused["error"].as_str().unwrap();
    assert!(
        reason.contains("path `nowhere.rs` matches no file"),
        "{reason}"
    );
    let events = daemon.events(conversation);
    let started = of_kind(&events, "code_review_started");
    let started = started.last().expect("a started review");
    assert_eq!(started["turn_id"], refused["turn"]);
    let payload = started["payload"].clone();
    assert_eq!(payload["scope"], json!({"commit": "HEAD"}));
    payload
}

/// The session holds the review that the event names.
fn assert_holds(daemon: &Daemon, conversation: &str, started: &Value) {
    let review = daemon.ask(ConversationRequest::CodeReview {
        conversation: conversation.into(),
    });
    assert_eq!(review["review"], started["review"], "{review}");
    assert_eq!(review["scope"], json!({"commit": "HEAD"}));
    let choices = json!({"reviewers": 2, "trifles": true, "topic": "both"});
    assert_eq!(review["choices"], choices);
}

#[test]
fn a_review_asked_for_in_chat_starts_and_the_next_one_gets_a_new_session() {
    let directory = common::tempdir();
    let root = directory.path().canonicalize().unwrap();
    let project = project(&root);
    let daemon = start_daemon(&root, &project);
    let start = Request::Control(ControlRequest::Start);
    let session = daemon.client.call(&start).unwrap();
    let conversation = session["id"].as_str().unwrap();

    daemon.send(conversation, "Review the last commit");
    let first = started_after_a_refusal(&daemon, &root, conversation);
    assert_eq!(first["moved_to"], Value::Null);
    assert_holds(&daemon, conversation, &first);
    let reframed = of_kind(&daemon.events(conversation), "interview_reframing").len();
    assert_eq!(reframed, 0, "a review is not reframed");

    daemon.send(conversation, "Review it once more");
    let second = started_after_a_refusal(&daemon, &root, conversation);
    let other = second["moved_to"]["conversation"].as_str().unwrap();
    assert_ne!(other, conversation);
    assert_holds(&daemon, other, &second);
    assert_holds(&daemon, conversation, &first);
}
