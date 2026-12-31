//! A repository with a few size violations, and a runtime with one session on
//! it.

use crate::common::{self, TestDir};
use antislop::config::Config;
use antislop::lean::code_review::{Choices, Resolved, Scope};
use antislop::lean::store::{CodeReview, ReviewFinding};
use antislop::lean::{Core, Startup};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

pub const LONG: &str = "fn long() {\n    one();\n    two();\n    three();\n}\n";
pub const SPACES: &str = "fn spaces() {} \n";

pub struct Project {
    pub directory: TestDir,
    pub root: PathBuf,
    pub config: Config,
    pub core: Arc<Core>,
    pub conversation: String,
}

impl Project {
    /// `src/long.rs` and `src/spaces.rs` break one size rule each.
    pub fn new() -> Self {
        Self::with_commands(&["true".into()])
    }

    pub fn with_commands(commands: &[String]) -> Self {
        let files = [("src/long.rs", LONG), ("src/spaces.rs", SPACES)];
        Self::holding(&files, |_| config(commands))
    }

    /// A project of committed `files`; `configure` is given the directory that
    /// holds it.
    pub fn holding(files: &[(&str, &str)], configure: impl FnOnce(&Path) -> Config) -> Self {
        Self::opened(files, configure, true)
    }

    /// Like [`Project::holding`]; without `git` the directory is in no
    /// repository.
    pub fn opened(
        files: &[(&str, &str)],
        configure: impl FnOnce(&Path) -> Config,
        git: bool,
    ) -> Self {
        let directory = common::tempdir();
        let root = sources(directory.path(), files, git);
        let config = configure(directory.path());
        let core = Core::open(&directory.path().join("state"), config.clone()).unwrap();
        let conversation = match git {
            true => core.store.create_conversation(root.to_str().unwrap()),
            false => core.start(&root),
        };
        Self {
            conversation: conversation.unwrap().id,
            directory,
            root,
            config,
            core,
        }
    }

    pub fn resolved(&self) -> Resolved {
        let core = &self.core;
        core.resolve_review_scope(&self.conversation, &Scope::Project)
            .unwrap()
    }

    /// Ends the daemon and starts it again on the same state.
    pub fn restart(self) -> Self {
        self.restart_after(|_| {})
    }

    /// [`Project::restart`], with `meanwhile` changing the state directory
    /// while the daemon is down.
    pub fn restart_after(self, meanwhile: impl FnOnce(&Path)) -> Self {
        self.restart_with(Startup::Resume, meanwhile)
    }

    /// [`Project::restart_after`], starting again as `startup` says.
    pub fn restart_with(self, startup: Startup, meanwhile: impl FnOnce(&Path)) -> Self {
        common::wait_until("the core is let go", || Arc::strong_count(&self.core) == 1);
        drop(self.core);
        let state = self.directory.path().join("state");
        meanwhile(&state);
        let core = Core::open_with(&state, self.config.clone(), startup).unwrap();
        Self { core, ..self }
    }

    pub fn start(&self, resolved: &Resolved) -> antislop::Result<String> {
        let choices = Choices::for_scope(&Scope::Project);
        self.core
            .start_code_review(&self.conversation, &Scope::Project, resolved, choices)
    }

    /// Starts a review of `scope` as the project holds it now.
    pub fn review(&self, scope: &Scope) -> antislop::Result<String> {
        let core = &self.core;
        let resolved = core.resolve_review_scope(&self.conversation, scope)?;
        let choices = Choices::for_scope(scope);
        core.start_code_review(&self.conversation, scope, &resolved, choices)
    }

    /// Gives the next review a session of its own.
    pub fn new_session(&mut self) {
        let root = self.root.to_str().unwrap();
        let conversation = self.core.store.create_conversation(root);
        self.conversation = conversation.unwrap().id;
    }

    /// Waits for the session to be idle and returns its review.
    pub fn finished(&self) -> CodeReview {
        common::wait_until("the review ends", || self.core.is_idle(&self.conversation));
        let review = self.core.store.code_review(&self.conversation);
        review.unwrap().unwrap()
    }

    pub fn findings(&self, review: &str) -> Vec<ReviewFinding> {
        let page = self.core.store.code_review_findings(review, (0, 0), 100);
        page.unwrap()
    }
}

/// Writes `files` to a `project` below `directory` and, with `git`, commits
/// them.
fn sources(directory: &Path, files: &[(&str, &str)], git: bool) -> PathBuf {
    let root = directory.join("project");
    fs::create_dir(&root).unwrap();
    if git {
        common::initialize_git_project(&root);
    }
    for (path, content) in files {
        write(&root, path, content);
    }
    if git {
        commit(&root, "sources");
    }
    root
}

/// No agent can start under this name, so no test reaches a model.
pub const NO_AGENT: &str = "/nonexistent/antislop-test-agent";

/// Short functions only.
pub fn config(commands: &[String]) -> Config {
    let example = include_str!("../fixtures/one-profile.toml")
        .replace("provider = \"agy\"", "provider = \"codex\"")
        .replace(
            "command = [\"codex\"]",
            &format!("command = [{NO_AGENT:?}]"),
        );
    let toml = format!("{example}\n[code_size]\nmax_function_lines = 3\n");
    let mut config = Config::from_toml(&toml).unwrap();
    let commands: Vec<_> = commands.iter().map(String::as_str).collect();
    common::run_commands(&mut config, &commands);
    config
}

/// The file `suffix` names beside a fixture CLI, which steers it.
pub fn control_file(cli: &Path, suffix: &str) -> PathBuf {
    let mut path = cli.to_path_buf().into_os_string();
    path.push(suffix);
    path.into()
}

pub fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Git's output; the test fails with its error.
pub fn run(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git").args(args).current_dir(root).output();
    let output = output.unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap()
}

pub fn commit(root: &Path, message: &str) {
    run(root, &["add", "-A"]);
    commit_index(root, &["-m", message]);
}

/// Commits what is staged, under the identity of the tests.
pub fn commit_index(root: &Path, args: &[&str]) {
    let commit = ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q"];
    run(root, &[&commit[..], args].concat());
}
