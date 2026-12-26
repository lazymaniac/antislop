//! The offer, made once per repository, to review the whole project.

#[path = "offer/daemon.rs"]
mod daemon;

use crate::common::{self, TestDir};
use crate::freshness::{marked, naming, preview};
use crate::project::{commit, config, run, write};
use antislop::lean::Core;
use antislop::lean::tasks::Team;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Two source files of three lines in all.
const SOURCES: [(&str, &str); 2] = [("a.rs", "fn a() {}\n"), ("b.rs", "fn b() {}\n// b\n")];

/// A repository and a runtime that has no session of it yet.
struct Repository {
    directory: TestDir,
    root: PathBuf,
    core: Option<Arc<Core>>,
}

impl Repository {
    /// `files` committed on top of an empty first commit.
    fn holding(files: &[(&str, &str)]) -> Self {
        let directory = common::tempdir();
        let root = repository(directory.path(), "project");
        add(&root, files);
        let core = Some(open(directory.path()));
        Self {
            directory,
            root,
            core,
        }
    }

    fn core(&self) -> &Arc<Core> {
        self.core.as_ref().unwrap()
    }

    fn start(&self) -> String {
        self.start_in(&self.root)
    }

    fn start_in(&self, project: &Path) -> String {
        self.core().start(project).unwrap().id
    }

    fn restart(&mut self) {
        drop(self.core.take());
        self.core = Some(open(self.directory.path()));
    }

    /// A linked worktree of the repository.
    fn worktree(&self) -> PathBuf {
        let path = self.directory.path().join("worktree");
        let target = path.to_str().unwrap();
        run(
            &self.root,
            &["worktree", "add", "--quiet", "--detach", target],
        );
        path
    }

    fn events(&self, conversation: &str, kind: &str) -> Vec<Value> {
        let events = self.core().store.events_since(conversation, 0, 500);
        let events = events.unwrap().into_iter();
        let wanted = events.filter(|event| event.kind == kind);
        wanted.map(|event| event.payload).collect()
    }

    fn offers(&self, conversation: &str) -> Vec<Value> {
        self.events(conversation, "review_offered")
    }

    fn database(&self) -> rusqlite::Connection {
        database(self.directory.path())
    }

    /// The state of every offer row.
    fn states(&self) -> Vec<String> {
        states(&self.database())
    }
}

fn repository(directory: &Path, name: &str) -> PathBuf {
    let root = directory.join(name);
    std::fs::create_dir(&root).unwrap();
    common::initialize_git_project(&root);
    root
}

fn add(root: &Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        write(root, path, content);
    }
    if !files.is_empty() {
        commit(root, "files");
    }
}

fn open(directory: &Path) -> Arc<Core> {
    Core::open(&directory.join("state"), config(&[])).unwrap()
}

fn database(directory: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(directory.join("state/core.db")).unwrap()
}

fn states(database: &rusqlite::Connection) -> Vec<String> {
    let mut statement = database.prepare("SELECT state FROM review_offers").unwrap();
    let rows = statement.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn the_first_conversation_of_a_repository_gets_one_offer_with_counts() {
    let mut repository = Repository::holding(&SOURCES);

    let first = repository.start();

    assert_eq!(repository.offers(&first), [json!({"files": 2, "lines": 3})]);
    assert!(repository.offers(&repository.start()).is_empty());
    repository.restart();
    assert!(repository.offers(&repository.start()).is_empty());
    assert_eq!(repository.states(), ["open"]);
}

#[test]
fn an_answered_offer_starts_nothing_and_is_not_made_again() {
    for (accept, state) in [(true, "accepted"), (false, "declined")] {
        let repository = Repository::holding(&SOURCES);
        let first = repository.start();
        let core = repository.core();

        core.answer_review_offer(&first, accept).unwrap();
        core.answer_review_offer(&first, accept).unwrap();
        let other = core.answer_review_offer(&first, !accept).unwrap_err();

        assert!(other.to_string().contains("already answered"), "{other}");
        let answers = repository.events(&first, "review_offer_answered");
        assert_eq!(answers, [json!({"accept": accept})]);
        assert!(core.is_idle(&first));
        assert!(core.sessions(&first).unwrap().is_empty());
        assert!(core.store.code_review(&first).unwrap().is_none());
        assert!(repository.offers(&repository.start()).is_empty());
        core.delete_session(&first, false).unwrap();
        assert_eq!(repository.states(), [state]);
    }
}

#[test]
fn deleting_the_session_of_an_open_offer_declines_it() {
    let repository = Repository::holding(&SOURCES);
    let first = repository.start();

    repository.core().delete_session(&first, false).unwrap();

    assert_eq!(repository.states(), ["declined"]);
    assert!(repository.offers(&repository.start()).is_empty());
}

#[test]
fn a_second_worktree_shares_the_decision() {
    let repository = Repository::holding(&SOURCES);
    let worktree = repository.worktree();
    repository.start();

    let second = repository.start_in(&worktree);

    assert!(repository.offers(&second).is_empty());
    assert_eq!(repository.states(), ["open"]);
}

#[test]
fn a_session_made_for_fixes_gets_no_offer() {
    let project = naming(&["src/a.rs:1: bad"]);
    write(&project.root, "src/a.rs", "// a\n");
    commit(&project.root, "a");
    marked(&project, |finding| finding.check.starts_with("cmd:"));
    let token = preview(&project).token.clone();

    let core = &project.core;
    let session = core.fix_findings(&project.conversation, &token, Team::SmallChange);

    let events = core.store.events_since(&session.unwrap(), 0, 500).unwrap();
    assert!(events.iter().all(|event| event.kind != "review_offered"));
    assert!(states(&database(project.directory.path())).is_empty());
}

#[test]
fn an_earlier_conversation_under_another_worktree_path_leaves_no_offer() {
    let repository = Repository::holding(&SOURCES);
    let worktree = repository.worktree();
    let store = &repository.core().store;
    // Recorded without an identity, so that the path has to be resolved.
    store
        .create_conversation(worktree.to_str().unwrap())
        .unwrap();

    let first = repository.start();

    assert!(repository.offers(&first).is_empty());
    assert_eq!(repository.states(), ["not_offered"]);
}

#[test]
fn a_database_from_before_the_offer_leaves_none_after_the_worktree_is_gone() {
    let repository = Repository::holding(&SOURCES);
    let worktree = repository.worktree();
    repository.start_in(&worktree);
    repository
        .database()
        .execute("DELETE FROM review_offers", [])
        .unwrap();
    let target = worktree.to_str().unwrap();
    run(&repository.root, &["worktree", "remove", "--force", target]);

    let first = repository.start();

    assert!(repository.offers(&first).is_empty());
    assert_eq!(repository.states(), ["not_offered"]);
}

#[test]
fn a_conversation_of_another_repository_does_not_count() {
    let repository = Repository::holding(&SOURCES);
    let other = self::repository(repository.directory.path(), "other");
    let store = &repository.core().store;
    store.create_conversation(other.to_str().unwrap()).unwrap();

    let first = repository.start();

    assert_eq!(repository.offers(&first).len(), 1);
}

#[test]
fn a_project_without_source_code_stays_undecided() {
    let files: [&[(&str, &str)]; 2] = [&[], &[("README.md", "# project\n")]];
    for files in files {
        let repository = Repository::holding(files);
        let empty = repository.start();
        assert!(repository.offers(&empty).is_empty());
        assert!(repository.states().is_empty());

        repository.core().delete_session(&empty, false).unwrap();
        add(&repository.root, &SOURCES);

        assert_eq!(repository.offers(&repository.start()).len(), 1);
    }
}

#[test]
fn a_project_without_a_commit_stays_undecided() {
    let repository = Repository::holding(&[]);
    let unborn = repository.directory.path().join("unborn");
    std::fs::create_dir(&unborn).unwrap();
    run(&unborn, &["init", "--quiet", "--initial-branch=main"]);
    write(&unborn, "a.rs", "fn a() {}\n");

    assert!(repository.core().start(&unborn).is_err());
    assert!(repository.states().is_empty());

    commit(&unborn, "a");
    assert_eq!(repository.offers(&repository.start_in(&unborn)).len(), 1);
}

#[test]
fn a_project_that_cannot_be_counted_starts_without_an_offer() {
    let repository = Repository::holding(&SOURCES);
    std::fs::write(repository.root.join(".git/index"), "broken").unwrap();

    let first = repository.start();

    assert!(repository.offers(&first).is_empty());
    assert!(repository.states().is_empty());
}
