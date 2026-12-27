//! A review asked for in chat goes to the review screen.

use super::{common, shim_records, support};
use antislop::lean::daemon::{
    Client, ControlRequest, ConversationRequest, HistoryRequest, Request,
};
use serde_json::{Value, json};
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const ORCHESTRATOR: &str = r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.argv[-1]
def review(scope):
    return '```code_review\n' + json.dumps({'scope': scope, 'note': 'The last commit.'}) + '\n```'
if 'Then call submit_reframing' in prompt:
    answer = '```reframing\n' + json.dumps({k: 'none' for k in ['expert_contrast', 'rawest_material', 'methods_and_tools', 'independent_evidence', 'reframed_request']}) + '\n```'
elif 'open_code_review was refused' in prompt:
    answer = review({'commit': 'HEAD'})
elif 'SESSION RIGOR: code-review' in prompt:
    answer = review({'paths': ['nowhere.rs']})
else:
    answer = 'Nothing to prepare.'
# Every new CLI process has its own thread, as the real one does.
thread = sys.argv[-2] if 'resume' in sys.argv else 'review-%d' % os.getppid()
print(json.dumps({'type': 'thread.started', 'thread_id': thread}))
print(json.dumps({'type': 'item.completed', 'item': {'type': 'agent_message', 'text': answer}}))
print(json.dumps({'type': 'turn.completed'}))
"#;

struct Daemon {
    child: common::ChildGuard,
    client: Client,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        common::stop_daemon(&self.client);
        self.child.stop();
    }
}

fn start_daemon(root: &Path, project: &Path) -> Daemon {
    let script = root.join("codex");
    fs::write(&script, ORCHESTRATOR).unwrap();
    support::install_task_protocol(&script);
    common::interactive(&script);
    let config = root.join("antislop.toml");
    fs::write(&config, common::fixture_config_toml(&script, None)).unwrap();
    common::runtime_environment(project);
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_antislop"))
        .arg("__core")
        .args([project, &config, &state])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap();
    let client = Client::at(&state);
    let identity = Request::Control(ControlRequest::Identity);
    common::wait_until("daemon did not start", || client.call(&identity).is_ok());
    Daemon { child, client }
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
        let run = Command::new("git")
            .args(arguments)
            .current_dir(&project)
            .status();
        assert!(run.unwrap().success());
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

/// The tools of each CLI started since `before` launches.
fn tools_since(root: &Path, before: usize) -> Vec<String> {
    let launches = shim_records(root, ".launches");
    launches[before..]
        .iter()
        .map(|launch| launch["tools"].to_string())
        .collect()
}

fn assert_not_offered(daemon: &Daemon, root: &Path, conversation: &str) {
    let tools = tools_since(root, 0);
    assert!(
        tools
            .iter()
            .all(|tools| !tools.contains("open_code_review")),
        "{tools:?}"
    );
    assert!(of_kind(&daemon.events(conversation), "code_review_requested").is_empty());
}

/// The refused scope went back to the agent within the turn that then
/// recorded the request.
fn assert_recorded_after_a_refusal(daemon: &Daemon, root: &Path, conversation: &str) {
    let rejections = shim_records(root, ".rejections");
    let [refused] = rejections.as_slice() else {
        panic!("{rejections:?}");
    };
    let reason = refused["error"].as_str().unwrap();
    assert!(
        reason.contains("path `nowhere.rs` matches no file"),
        "{reason}"
    );

    let events = daemon.events(conversation);
    let [requested] = of_kind(&events, "code_review_requested")[..] else {
        panic!("{events:?}");
    };
    assert_eq!(requested["turn_id"], refused["turn"]);
    assert_eq!(
        requested["payload"],
        json!({"scope": {"commit": "HEAD"}, "note": "The last commit."})
    );
}

fn assert_no_review_started(daemon: &Daemon, conversation: &str) {
    assert!(of_kind(&daemon.events(conversation), "code_review_progress").is_empty());
    let review = daemon.ask(ConversationRequest::CodeReview {
        conversation: conversation.into(),
    });
    assert_eq!(review, Value::Null);
}

#[test]
fn a_review_asked_for_in_chat_prepares_the_screen_and_starts_no_review() {
    let directory = common::tempdir();
    let root = directory.path().canonicalize().unwrap();
    let project = project(&root);
    let daemon = start_daemon(&root, &project);
    let start = Request::Control(ControlRequest::Start);
    let session = daemon.client.call(&start).unwrap();
    let conversation = session["id"].as_str().unwrap();

    daemon.send(conversation, "Review the last commit");
    assert_not_offered(&daemon, &root, conversation);

    let ordinary = shim_records(&root, ".launches").len();
    daemon.ask(ConversationRequest::SelectTeam {
        conversation: conversation.into(),
        team: "code-review".into(),
        reason: String::new(),
    });
    daemon.send(conversation, "Review the last commit again");
    let tools = tools_since(&root, ordinary);
    assert!(
        tools.iter().any(|tools| tools.contains("open_code_review")),
        "{tools:?}"
    );
    assert_recorded_after_a_refusal(&daemon, &root, conversation);
    assert_no_review_started(&daemon, conversation);
}
