//! A project in no Git repository: it opens, is reviewed from a private
//! repository below the state directory and stays as it is.

use crate::common;
use crate::judged::fixture::{Agents, result, status};
use crate::project::{Project, commit, config, run};
use crate::runner::file_hashes;
use antislop::config::Config;
use antislop::hash;
use antislop::lean::Core;
use antislop::lean::code_review::{CheckStatus, FixCheck, Offered, Scope};
use antislop::lean::store::{CodeReview, ReviewState};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Names a place and fails.
const PLACED: &str = "echo 'src/a.rs:1: bad'; exit 1";
/// Passes only where the source is and the ignored file is not.
const CHECKOUT: &str = "test -f src/a.rs && test ! -e ignored.rs";
/// Fails every time, so it is run for every review.
const FAILS: &str = "cat src/a.rs; exit 1";
const NO_GIT: &str = "the project has no Git repository";

fn hashes(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut found = BTreeMap::new();
    file_hashes(root, &mut found);
    found
}

fn private(project: &Project, session: &str) -> PathBuf {
    let state = project.directory.path().join("state");
    let name = format!("{}.git", hash(session.as_bytes()));
    state
        .canonicalize()
        .unwrap()
        .join("code-reviews")
        .join(name)
}

fn command_status(review: &CodeReview, command: &str) -> CheckStatus {
    let mut inventory = review.inventory.iter();
    let check = inventory.find(|check| check.text == command).unwrap();
    status(review, &check.id)
}

/// The size rules, the commands, the check agents and the gates.
fn assert_every_kind_of_result(review: &CodeReview) {
    assert_eq!(review.state, ReviewState::Complete);
    let reached = |found: &CheckStatus| *found != CheckStatus::NotReached;
    let mut statuses = review.results.iter().map(|result| result.status);
    assert!(
        statuses.all(|found| reached(&found)),
        "{:?}",
        review.results
    );
    assert_eq!(command_status(review, PLACED), CheckStatus::Failed);
    assert_eq!(command_status(review, CHECKOUT), CheckStatus::Passed);
    for check in ["size:trailing_spaces", "H003", "R900", "gate:code-quality"] {
        let found = result(review, check);
        assert_eq!(found.status, CheckStatus::Failed, "{found:?}");
    }
    let files = review.files_in_full().map(|file| file.path.as_str());
    assert_eq!(files.collect::<Vec<_>>(), [".gitignore", "src/a.rs"]);
}

fn planted() -> [(&'static str, String); 3] {
    [
        (".gitignore", "ignored.rs\ntarget/\n".into()),
        ("ignored.rs", "// PLANTED\n".into()),
        ("src/a.rs", "fn a() {} \n// PLANTED\n".into()),
    ]
}

#[test]
fn a_directory_without_git_is_reviewed_and_stays_as_it_is() {
    let commands = |config: &mut Config| {
        config.verification.commands = vec![PLACED.into(), CHECKOUT.into()];
    };
    let agents = Agents::opened(&planted(), commands, false);
    let project = &agents.project;
    let before = hashes(&project.root);

    let review = agents.start();
    let finished = agents.finished();

    assert_every_kind_of_result(&finished);
    assert!(!project.findings(&review).is_empty());
    assert!(!project.root.join(".git").exists());
    assert_eq!(hashes(&project.root), before);
    assert!(private(project, &project.conversation).is_dir());
}

#[test]
fn an_unreadable_file_is_named_and_skipped() {
    let files = [("src/a.rs", "fn a() {}\n"), ("src/secret.rs", "s\n")];
    let project = Project::opened(&files, |_| config(&[]), false);
    let secret = project.root.join("src/secret.rs");
    fs::set_permissions(&secret, Permissions::from_mode(0o000)).unwrap();
    // Permissions do not stop root, so there is nothing to test then.
    if File::open(&secret).is_ok() {
        return;
    }
    let resolved = project.resolved();
    fs::set_permissions(&secret, Permissions::from_mode(0o644)).unwrap();

    let skipped = &resolved.skipped[0];
    assert_eq!(skipped.path, "src/secret.rs");
    assert!(skipped.unreadable);
    let reason = &skipped.reason;
    assert!(reason.contains("Permission denied"), "{reason}");
}

fn assert_no_history_scope(project: &Project) {
    let range = Scope::Range {
        from: "main".into(),
        to: "HEAD".into(),
    };
    let scopes = [Scope::Commit("HEAD".into()), range, Scope::WorkingDiff];
    for scope in scopes {
        let core = &project.core;
        let refused = core.resolve_review_scope(&project.conversation, &scope);
        let refused = refused.unwrap_err().to_string();
        assert_eq!(refused, format!("review scope {scope}: {NO_GIT}"));
    }
}

/// Files and names are there without a history, commits are not.
#[test]
fn a_scope_is_chosen_from_files_and_names_without_a_repository() {
    let files = [("src/a.rs", "pub fn opens() {}\n"), ("README.md", "# a\n")];
    let project = Project::opened(&files, |_| config(&[]), false);
    let before = hashes(&project.root);
    let offered = |offered| {
        let core = &project.core;
        core.suggest_review_scopes(&project.conversation, offered)
    };
    let values = |found| -> Vec<String> {
        let entries = offered(found).unwrap().entries.into_iter();
        entries.map(|entry| entry.value).collect()
    };
    let paths = values(Offered::Paths);
    assert!(paths.contains(&"src/a.rs".into()), "{paths:?}");
    assert!(paths.contains(&"src/".into()), "{paths:?}");
    assert_eq!(values(Offered::Symbols), ["opens"]);
    for history in [Offered::Commits, Offered::Revisions] {
        assert_eq!(offered(history).unwrap_err().to_string(), NO_GIT);
    }
    assert_eq!(hashes(&project.root), before);
}

fn assert_no_fix(project: &Project) {
    let check = project.core.preview_fix(&project.conversation).unwrap();
    let FixCheck::Blocked(reason) = check else {
        panic!("{check:?}");
    };
    assert!(reason.starts_with("fixing needs Git"), "{reason}");
    assert!(reason.contains("no Git repository"), "{reason}");
    assert!(reason.ends_with("review it again"), "{reason}");
}

#[test]
fn what_needs_history_or_a_fix_says_that_there_is_no_repository() {
    let files = [("src/a.rs", "fn a() {} \n")];
    let project = Project::opened(&files, |_| config(&[]), false);
    assert_no_history_scope(&project);

    let review = project.start(&project.resolved()).unwrap();
    project.finished();
    assert_no_fix(&project);
    let events = project
        .core
        .store
        .events_since(&project.conversation, 0, 500);
    let mut events = events.unwrap().into_iter();
    assert!(events.all(|event| event.kind != "review_offered"));

    // The snapshot stays where it was made.
    run(&project.root, &["init", "--quiet", "--initial-branch=main"]);
    commit(&project.root, "later");
    assert_no_fix(&project);
    assert!(!project.findings(&review).is_empty());
    project
        .core
        .delete_session(&project.conversation, false)
        .unwrap();
    assert!(!private(&project, &project.conversation).exists());
}

#[test]
fn a_plan_that_changes_code_is_refused() {
    let agents = Agents::opened(&planted(), |_| {}, false);
    let (project, core) = (&agents.project, &agents.project.core);
    let before = hashes(&project.root);

    let session = &project.conversation;
    core.direct_execute(session, "Change src/a.rs").unwrap();
    common::wait_until("the task is refused", || {
        let tasks = core.store.latest_plan(session).unwrap();
        tasks.iter().any(|task| {
            let feedback = task.feedback.as_ref();
            let reason = feedback.map(ToString::to_string).unwrap_or_default();
            reason.contains("need the project to be a git repository")
        })
    });

    assert!(!project.root.join(".git").exists());
    assert_eq!(hashes(&project.root), before);
    common::wait_until("the session is idle", || core.is_idle(session));
    assert!(!restart_reports_a_lost_branch(agents.project));
}

/// As a session holds it that named its branch while its project had Git.
fn name_a_branch(project: &Project) {
    let database = project.directory.path().join("state/core.db");
    let insert = "INSERT INTO session_branch_names(conversation,branch) VALUES(?1,'feat/notes')";
    let database = Connection::open(database).unwrap();
    database.execute(insert, [&project.conversation]).unwrap();
}

fn restart_reports_a_lost_branch(project: Project) -> bool {
    let project = project.restart();
    let store = &project.core.store;
    let events = store.events_since(&project.conversation, 0, 10_000);
    let failed = "could not recover session integration branch";
    let mut payloads = events.unwrap().into_iter().map(|event| event.payload);
    payloads.any(|payload| payload.to_string().contains(failed))
}

#[test]
fn a_named_branch_is_missed_in_a_broken_repository_and_not_without_git() {
    let without = Project::opened(&[("a.rs", "fn a() {}\n")], |_| config(&[]), false);
    name_a_branch(&without);
    assert!(!restart_reports_a_lost_branch(without));

    // As a linked worktree whose repository was removed.
    let broken = Project::new();
    name_a_branch(&broken);
    fs::remove_dir_all(broken.root.join(".git")).unwrap();
    fs::write(broken.root.join(".git"), "gitdir: /nonexistent\n").unwrap();
    assert!(restart_reports_a_lost_branch(broken));
}

#[test]
fn a_subdirectory_and_a_repository_without_main_are_refused() {
    let project = Project::new();
    let below = project.core.start(&project.root.join("src"));
    let below = below.unwrap_err().to_string();
    assert!(below.contains("must be the Git worktree root"), "{below}");

    run(&project.root, &["branch", "-m", "main", "trunk"]);
    let trunk = project.core.start(&project.root).unwrap_err().to_string();
    assert!(trunk.contains("main"), "{trunk}");
}

#[test]
fn a_project_that_holds_the_state_directory_is_refused_by_its_name() {
    let directory = common::tempdir();
    let root = directory.path().canonicalize().unwrap();
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    let state = root.join(".local/state/antislop");
    let core = Core::open(&state, config(&[])).unwrap();
    let session = core.start(&root).unwrap().id;

    let refused = core.resolve_review_scope(&session, &Scope::Project);
    let refused = refused.unwrap_err().to_string();

    let named = format!("holds the state directory {};", state.display());
    assert!(refused.contains(&named), "{refused}");
    assert!(!state.join("code-reviews").exists());
}

/// Git reads this option from the user's configuration alone, which a test can
/// only name for another process: the first test of this file runs in one.
#[test]
fn a_user_who_allows_only_explicit_bare_repositories_is_reviewed_too() {
    let directory = common::tempdir();
    let settings = directory.path().join("gitconfig");
    fs::write(&settings, "[safe]\n\tbareRepository = explicit\n").unwrap();
    let test = "no_git::a_directory_without_git_is_reviewed_and_stays_as_it_is";

    let mut run = Command::new(env::current_exe().unwrap());
    run.args(["--exact", test]);
    let output = run.env("GIT_CONFIG_GLOBAL", &settings).output().unwrap();

    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

/// Reviews the project in a new session and returns it.
fn reviewed_again(project: &mut Project) -> String {
    let session = project.core.start(&project.root).unwrap().id;
    project.conversation = session.clone();
    project.start(&project.resolved()).unwrap();
    let finished = project.finished();
    assert_eq!(command_status(&finished, FAILS), CheckStatus::Failed);
    session
}

/// A session that only previewed a scope.
fn previewed(project: &mut Project) -> String {
    project.conversation = project.core.start(&project.root).unwrap().id;
    project.resolved();
    project.conversation.clone()
}

#[test]
fn private_repositories_go_with_their_session_or_without_a_review() {
    let commands = |_: &Path| config(&[FAILS.into()]);
    let mut project = Project::opened(&[("src/a.rs", "fn a() {}\n")], commands, false);
    let first = reviewed_again(&mut project);
    let unused = previewed(&mut project);
    // Its command runs in the checkout that the first review left behind.
    let second = reviewed_again(&mut project);
    assert!(private(&project, &unused).is_dir());

    let mut project = project.restart();

    assert!(!private(&project, &unused).exists());
    assert!(private(&project, &first).is_dir());
    project.core.delete_session(&first, false).unwrap();
    project.core.delete_session(&second, false).unwrap();
    assert!(!private(&project, &first).exists());
    assert!(!private(&project, &second).exists());
    // The checkout of the commands belongs to a repository that is gone.
    reviewed_again(&mut project);
}
