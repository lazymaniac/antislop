//! A repository with a few size violations, and a runtime with one session on
//! it.

use crate::common::{self, TestDir};
use antislop::config::Config;
use antislop::lean::Core;
use antislop::lean::code_review::{Resolved, Scope, resolve};
use antislop::lean::store::{CodeReview, ReviewFinding};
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
        let directory = common::tempdir();
        let root = directory.path().join("project");
        std::fs::create_dir(&root).unwrap();
        common::initialize_git_project(&root);
        for (path, content) in files {
            write(&root, path, content);
        }
        commit(&root, "sources");
        let config = configure(directory.path());
        let core = Core::open(&directory.path().join("state"), config.clone()).unwrap();
        let conversation = core.store.create_conversation(root.to_str().unwrap());
        Self {
            conversation: conversation.unwrap().id,
            directory,
            root,
            config,
            core,
        }
    }

    pub fn resolved(&self) -> Resolved {
        resolve(&self.root, &Scope::Project).unwrap()
    }

    pub fn start(&self, resolved: &Resolved) -> antislop::Result<String> {
        self.core
            .start_code_review(&self.conversation, &Scope::Project, resolved)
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

/// No agent can start under this name, so no test reaches a model.
pub const NO_AGENT: &str = "/nonexistent/antislop-test-agent";

/// Short functions only.
pub fn config(commands: &[String]) -> Config {
    let example = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"codex\"")
        .replace("binary = \"codex\"", &format!("binary = {NO_AGENT:?}"));
    let toml = format!("{example}\n[code_size]\nmax_function_lines = 3\n");
    let mut config = Config::from_toml(&toml).unwrap();
    config.verification.commands = commands.to_vec();
    config
}

pub fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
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
