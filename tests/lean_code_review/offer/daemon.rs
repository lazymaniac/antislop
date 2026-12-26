//! Answering the offer through a real daemon.

use super::{SOURCES, add, database, repository, states};
use crate::common::{self, ChildGuard, TestDir};
use crate::project::NO_AGENT;
use antislop::lean::daemon::{Client, Request};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

struct Daemon {
    client: Client,
    _child: ChildGuard,
    directory: TestDir,
}

impl Daemon {
    fn start() -> Self {
        Self::searching(|_| std::env::var_os("PATH").unwrap())
    }

    /// A daemon that finds its programs on the `PATH` that `search` gives for
    /// the directory of the test.
    fn searching(search: impl FnOnce(&Path) -> OsString) -> Self {
        let directory = common::tempdir();
        let root = directory.path().canonicalize().unwrap();
        let project = repository(&root, "project");
        add(&project, &SOURCES);
        let child = spawn(&root, &project, &search(&root));
        let client = Client::at(&root.join("state")).named();
        let daemon = Self {
            client,
            _child: child,
            directory,
        };
        common::wait_until("the daemon answers", || {
            daemon.call(json!({"op":"identity"})).is_ok()
        });
        daemon
    }

    fn call(&self, request: Value) -> antislop::Result<Value> {
        call(&self.client, request)
    }

    fn ok(&self, request: Value) -> Value {
        self.call(request).unwrap()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        common::stop_daemon(&self.client);
    }
}

fn call(client: &Client, request: Value) -> antislop::Result<Value> {
    let request: Request = serde_json::from_value(request).unwrap();
    client.call(&request)
}

fn spawn(root: &Path, project: &Path, search: &OsStr) -> ChildGuard {
    common::runtime_environment(project);
    let config = root.join("antislop.toml");
    let text = include_str!("../../../examples/antislop.toml");
    let text = text.replace("binary = \"codex\"", &format!("binary = {NO_AGENT:?}"));
    std::fs::write(&config, text).unwrap();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_antislop"));
    command.arg("__core").arg(project).arg(config).arg(state);
    command.env("PATH", search);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    ChildGuard::new(command.spawn().unwrap())
}

/// A `PATH` whose `git` lists a tree only after the 10 s a client usually
/// waits for a reply.
fn slow_git(directory: &Path) -> OsString {
    let tools = directory.join("bin");
    std::fs::create_dir(&tools).unwrap();
    let script = "#!/bin/sh\ncase \"$*\" in *ls-tree*) sleep 11;; esac\n\
        export PATH=\"${PATH#*:}\"\nexec git \"$@\"\n";
    std::fs::write(tools.join("git"), script).unwrap();
    std::fs::set_permissions(tools.join("git"), Permissions::from_mode(0o755)).unwrap();
    let inherited = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(tools).chain(std::env::split_paths(&inherited));
    std::env::join_paths(paths).unwrap()
}

fn kinds(daemon: &Daemon, conversation: &str) -> Vec<String> {
    let request = json!({"op":"events","conversation":conversation,"after":0,"wait_ms":0});
    let reply = daemon.ok(request);
    let events = reply["events"].as_array().unwrap().iter();
    events
        .map(|event| event["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_controlling_frontend_answers_once_and_no_turn_starts() {
    let daemon = Daemon::start();
    let started = daemon.ok(json!({"op":"start"}));
    let conversation = started["id"].as_str().unwrap();
    let answer = |accept: bool, operation: &str| {
        json!({"op":"answer_review_offer","conversation":conversation,"accept":accept,
            "operation_id":operation})
    };
    let operation = antislop::id();

    daemon.ok(answer(true, &operation));
    daemon.ok(answer(true, &operation));
    let different = daemon.call(answer(false, &antislop::id())).unwrap_err();
    let observer = Client::at(daemon.client.state_dir()).named();
    let observed = call(&observer, answer(true, &antislop::id())).unwrap_err();

    assert!(different.to_string().contains("already answered"));
    assert!(observed.to_string().starts_with("observer:"), "{observed}");
    let kinds = kinds(&daemon, conversation);
    let count = |wanted: &str| kinds.iter().filter(|kind| *kind == wanted).count();
    assert_eq!(count("review_offered"), 1);
    assert_eq!(count("review_offer_answered"), 1);
    assert!(kinds.iter().all(|kind| !kind.starts_with("turn")));
    let sessions = daemon.ok(json!({"op":"sessions","conversation":conversation}));
    assert_eq!(sessions, json!([]));
    assert_eq!(states(&database(daemon.directory.path())), ["accepted"]);
}

#[test]
fn a_start_that_counts_for_longer_than_a_usual_reply_still_replies() {
    let daemon = Daemon::searching(slow_git);

    let project = daemon.directory.path().join("project");
    let started = daemon.ok(json!({"op":"start","project":project}));

    let conversation = started["id"].as_str().unwrap();
    assert!(kinds(&daemon, conversation).contains(&"review_offered".to_owned()));
}
