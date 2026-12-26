//! The requests of the review screen, through a real daemon.

#[path = "code_review/control.rs"]
mod control;
#[path = "code_review/counts.rs"]
mod counts;
#[path = "code_review/fix.rs"]
mod fix;
#[path = "code_review/paging.rs"]
mod paging;
#[path = "code_review/preview.rs"]
mod preview;

use super::{DaemonGuard, common, fake_agy, fake_codex, write_config};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// One line with trailing spaces is one finding, all of one revision.
const SPACED_LINES: usize = 600;

/// A repository with many size findings and a daemon that serves it.
struct Screen {
    daemon: Option<DaemonGuard>,
    project: PathBuf,
    config: PathBuf,
    state: PathBuf,
    /// Where the held command writes `started` and waits for `release`.
    barrier: PathBuf,
    /// Removed last, after the daemon has stopped.
    _directory: common::TestDir,
}

impl Screen {
    /// The project's one command is the held one.
    fn held() -> Self {
        Self::new(common::held_command)
    }

    fn new(command: impl Fn(&Path) -> String) -> Self {
        Self::opened(command, true)
    }

    /// Without `git` the project is in no repository.
    fn opened(command: impl Fn(&Path) -> String, git: bool) -> Self {
        let directory = common::tempdir();
        let root = directory.path().canonicalize().unwrap();
        let (project, barrier) = (root.join("project"), root.join("barrier"));
        std::fs::create_dir(&barrier).unwrap();
        create_project(&project);
        if !git {
            std::fs::remove_dir_all(project.join(".git")).unwrap();
        }
        let config = write_config(&root, &fake_codex(&root), &fake_agy(&root));
        let text = std::fs::read_to_string(&config).unwrap();
        let commands = format!("[verification]\ncommands = [{:?}]", command(&barrier));
        std::fs::write(&config, format!("{text}\n{commands}\n")).unwrap();
        let state = root.join("state");
        Self {
            daemon: Some(DaemonGuard::start(&project, &config, &state)),
            project,
            config,
            state,
            barrier,
            _directory: directory,
        }
    }

    fn restart(&mut self) {
        drop(self.daemon.take());
        std::fs::remove_file(self.state.join("stopped")).unwrap();
        let daemon = DaemonGuard::start(&self.project, &self.config, &self.state);
        self.daemon = Some(daemon);
    }

    fn call_as(&self, client: Option<&str>, request: Value) -> Result<Value, String> {
        self.daemon.as_ref().unwrap().call_as(client, &request)
    }

    fn ok(&self, request: Value) -> Value {
        self.call_as(None, request).unwrap()
    }

    fn refused(&self, request: Value) -> String {
        self.call_as(None, request).unwrap_err()
    }

    fn session(&self) -> String {
        let started = self.ok(json!({"op":"start"}));
        started["id"].as_str().unwrap().to_owned()
    }

    fn review(&self, conversation: &str) -> Value {
        self.ok(json!({"op":"code_review","conversation":conversation}))
    }

    /// The review once it is no longer running.
    fn ended(&self, conversation: &str) -> Value {
        let mut review = Value::Null;
        common::wait_until("the review ends", || {
            review = self.review(conversation);
            review["state"] != "running"
        });
        review
    }

    fn wait_for_the_command(&self) {
        let started = self.barrier.join("started");
        common::wait_until("the command starts", || started.exists());
    }

    fn release_the_command(&self) {
        std::fs::write(self.barrier.join("release"), "").unwrap();
    }

    /// Every finding, read in pages of `limit`.
    fn findings(&self, conversation: &str, limit: usize) -> Vec<Value> {
        let mut rows: Vec<Value> = Vec::new();
        loop {
            let last = rows.last();
            let after = |key| last.map_or(0, |row: &Value| row[key].as_u64().unwrap());
            let page = self.ok(json!({"op":"review_findings","conversation":conversation,
                "after_revision":after("revision"),"after_number":after("number"),"limit":limit}));
            let found = page["findings"].as_array().unwrap();
            assert!(found.len() <= limit);
            rows.extend(found.iter().cloned());
            if page["more"] == false {
                return rows;
            }
        }
    }
}

impl Drop for Screen {
    /// Lets a command of a failed test end before the daemon stops.
    fn drop(&mut self) {
        let _ = std::fs::write(self.barrier.join("release"), "");
    }
}

fn create_project(project: &Path) {
    std::fs::create_dir_all(project.join("src")).unwrap();
    common::initialize_git_project(project);
    std::fs::write(
        project.join("src/spaces.rs"),
        "// spaced \n".repeat(SPACED_LINES),
    )
    .unwrap();
    std::fs::write(project.join("src/locked.rs"), "fn locked() {}\n").unwrap();
    std::fs::write(project.join("src/image.bin"), [0u8, 1, 2, 0]).unwrap();
    commit(project);
}

fn commit(project: &Path) {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    git(project, &["add", "-A"]);
    git(
        project,
        &[&identity[..], &["commit", "-qm", "sources"]].concat(),
    );
}

fn git(project: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(project)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn resolve(screen: &Screen, client: Option<&str>, conversation: &str, scope: Value) -> Value {
    let request = json!({"op":"resolve_review_scope","conversation":conversation,"scope":scope});
    screen.call_as(client, request).unwrap()
}

/// The request that starts what `preview` of the whole project showed.
fn start_of(conversation: &str, preview: &Value) -> Value {
    json!({"op":"start_code_review","conversation":conversation,"scope":"project",
        "commit":preview["commit"],"operation_id":antislop::id()})
}

/// Previews the whole project and starts its review.
fn start(screen: &Screen, conversation: &str) -> String {
    let preview = resolve(screen, None, conversation, json!("project"));
    let started = screen.ok(start_of(conversation, &preview));
    started["review"].as_str().unwrap().to_owned()
}

fn result_of<'a>(review: &'a Value, source: &str) -> &'a Value {
    let results = review["results"].as_array().unwrap();
    let mut results = results.iter();
    results.find(|result| result["source"] == source).unwrap()
}
