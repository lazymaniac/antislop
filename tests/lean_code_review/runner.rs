//! A review from start to deletion, with the parts the runtime has today.

use crate::project::{LONG, NO_AGENT, Project, commit, run, write};
use antislop::hash;
use antislop::lean::code_review::{CheckStatus, Pin, Resolved, Reviewed, Source, inventory};
use antislop::lean::store::{CodeReview, Event, ReviewFinding, ReviewState};
use std::collections::BTreeMap;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn place(finding: &ReviewFinding) -> (&str, &str, usize) {
    let path = finding.path.as_deref().unwrap();
    (finding.check.as_str(), path, finding.line.unwrap())
}

fn places(findings: &[ReviewFinding]) -> Vec<(&str, &str, usize)> {
    let mut places: Vec<_> = findings.iter().map(place).collect();
    places.sort_unstable();
    places
}

/// Size rules are measured and the command runs; every other check says why
/// it was not reached: no agent starts.
fn assert_one_result_per_check(project: &Project, resolved: &Resolved, review: &CodeReview) {
    let reviewed = Reviewed::new(&review.scope, &resolved.files);
    let checks = inventory(&project.config, reviewed).unwrap();
    assert_eq!(review.inventory, checks);
    let mut expected: Vec<&str> = checks.iter().map(|check| check.id.as_str()).collect();
    expected.sort_unstable();
    let results = review.results.iter();
    let listed: Vec<&str> = results.map(|result| result.check.as_str()).collect();
    assert_eq!(listed, expected);
    for check in checks.iter().filter(|check| check.source != Source::Size) {
        let mut results = review.results.iter();
        let result = results.find(|result| result.check == check.id).unwrap();
        let (status, note) = match check.source {
            Source::Command => (CheckStatus::Passed, ""),
            _ => (CheckStatus::NotReached, NO_AGENT),
        };
        assert_eq!(result.status, status, "{result:?}");
        assert!(result.note.contains(note), "{result:?}");
    }
}

fn size_statuses(review: &CodeReview) -> Vec<(&str, CheckStatus)> {
    let results = review.results.iter();
    let size = results.filter(|result| result.check.starts_with("size:"));
    size.map(|result| (result.check.as_str(), result.status))
        .collect()
}

fn events(project: &Project) -> Vec<Event> {
    let store = &project.core.store;
    store
        .events_since(&project.conversation, 0, 10_000)
        .unwrap()
}

/// A review adds no message and selects nothing; apart from its progress it
/// announces the turns of its agents and what they work on.
fn assert_only_progress_events(project: &Project, before: usize) {
    let events = events(project).split_off(before);
    let kinds = events.iter().map(|event| event.kind.as_str());
    let kinds: Vec<&str> = kinds.collect();
    assert!(kinds.contains(&"code_review_progress"), "{kinds:?}");
    let other = kinds
        .iter()
        .filter(|kind| !kind.starts_with("code_review_") && !kind.starts_with("turn_"));
    assert_eq!(other.count(), 0, "{kinds:?}");
    assert_eq!(events.last().unwrap().payload["state"], "complete");
}

#[test]
fn a_started_review_has_the_size_findings_and_a_result_for_every_check() {
    let project = Project::new();
    let resolved = project.resolved();
    write(&project.root, "src/long.rs", "fn long() {}\n");
    let before = events(&project).len();
    let review = project.start(&resolved).unwrap();
    write(&project.root, "src/spaces.rs", "fn spaces() {}\n");
    write(&project.root, "src/late.rs", LONG);
    commit(&project.root, "after the start");

    let finished = project.finished();

    assert_eq!(finished.id, review);
    assert_eq!(finished.state, ReviewState::Complete);
    let planted = [
        ("size:function_lines", "src/long.rs", 1),
        ("size:trailing_spaces", "src/spaces.rs", 1),
    ];
    assert_eq!(places(&project.findings(&review)), planted);
    assert_one_result_per_check(&project, &resolved, &finished);
    assert_size_statuses(&finished);
    assert_only_progress_events(&project, before);
    assert_listed_and_not_started_again(&project);
}

fn assert_size_statuses(review: &CodeReview) {
    let expected = [
        ("size:branches", CheckStatus::Passed),
        ("size:file_lines", CheckStatus::Passed),
        ("size:function_lines", CheckStatus::Failed),
        ("size:nesting", CheckStatus::Passed),
        ("size:parameters", CheckStatus::Passed),
        ("size:trailing_spaces", CheckStatus::Failed),
    ];
    assert_eq!(size_statuses(review), expected);
}

fn assert_listed_and_not_started_again(project: &Project) {
    let listed = project.core.conversations().unwrap();
    assert_eq!(listed[0].goal, "Code review: project");
    let again = project.start(&project.resolved()).unwrap_err();
    assert_eq!(
        again.to_string(),
        "this session already holds a code review"
    );
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_review_with_an_unreadable_file_completes_and_names_it() {
    let project = Project::new();
    let secret = project.root.join("src/secret.rs");
    write(&project.root, "src/secret.rs", "fn secret() {}\n");
    mode(&secret, 0o000);
    // Permissions do not stop root, so there is nothing to test then.
    if File::open(&secret).is_ok() {
        return;
    }
    let resolved = project.resolved();
    let review = project.start(&resolved).unwrap();
    let finished = project.finished();
    mode(&secret, 0o644);

    assert_eq!(finished.state, ReviewState::Complete);
    let skipped = project.core.store.code_review_skipped(&review, "", 10);
    let skipped = skipped.unwrap();
    assert_eq!(skipped, resolved.skipped);
    assert_eq!(skipped[0].path, "src/secret.rs");
    assert!(skipped[0].unreadable);
    let reason = &skipped[0].reason;
    assert!(reason.contains("Permission denied"), "{reason}");
}

pub fn file_hashes(directory: &Path, found: &mut BTreeMap<PathBuf, String>) {
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() {
            found.insert(path, hash(fs::read(entry.path()).unwrap()));
        } else if entry.file_name() != ".git" {
            file_hashes(&path, found);
        }
    }
}

/// Status, HEAD, the index and every file.
pub fn repository_state(root: &Path) -> (Vec<String>, BTreeMap<PathBuf, String>) {
    let status = run(root, &["status", "--porcelain"]);
    let head = run(root, &["rev-parse", "HEAD"]);
    let index = hash(fs::read(root.join(".git/index")).unwrap());
    let mut files = BTreeMap::new();
    file_hashes(root, &mut files);
    (vec![status, head, index], files)
}

/// One staged, one modified and one new file.
fn uncommitted_work(root: &Path) {
    write(root, "src/staged.rs", "fn staged() {} \n");
    run(root, &["add", "src/staged.rs"]);
    write(root, "src/spaces.rs", "fn spaces() {}  \n");
    write(root, "src/new.rs", LONG);
}

/// Only check agents had turns: nobody else was woken.
fn assert_no_turn(project: &Project) {
    let (core, conversation) = (&project.core, &project.conversation);
    let turn = core.store.last_turn(conversation, "orchestrator").unwrap();
    assert!(turn.is_none());
    let sessions = core.sessions(conversation).unwrap();
    let mut roles = sessions.iter().map(|session| session.role.as_str());
    assert!(roles.all(|role| role.starts_with("code-reviewer:")));
    let messages = core.store.messages_after(conversation, 0).unwrap();
    assert!(messages.is_empty());
}

#[test]
fn a_review_leaves_the_repository_alone_and_goes_with_its_session() {
    let project = Project::new();
    uncommitted_work(&project.root);
    let before = repository_state(&project.root);
    let resolved = project.resolved();
    let review = project.start(&resolved).unwrap();
    project.finished();
    assert_eq!(project.findings(&review).len(), 4);
    assert_eq!(repository_state(&project.root), before);
    assert_no_turn(&project);

    delete_with_a_leftover_checkout(&project, &review, &resolved.commit);

    assert_eq!(repository_state(&project.root), before);
}

/// As a daemon that died left it; a finished review has no checkout.
fn delete_with_a_leftover_checkout(project: &Project, review: &str, commit: &str) {
    let state = project.directory.path().join("state");
    let checkouts = state.join("code-reviews").join(review);
    assert!(!checkouts.exists());
    let pin = Pin {
        repository: &project.root,
        state: &state,
        review,
    };
    pin.checkout("head", commit).unwrap();
    let pinned = ["for-each-ref", "refs/antislop/code-review"];
    assert!(run(&project.root, &pinned).contains(commit));

    project
        .core
        .delete_session(&project.conversation, false)
        .unwrap();

    assert!(!checkouts.exists());
    assert_eq!(run(&project.root, &pinned), "");
    let worktrees = run(&project.root, &["worktree", "list", "--porcelain"]);
    // The checkout the commands ran in stays, to reuse its build output.
    assert!(!worktrees.contains("code-reviews"), "{worktrees}");
    let store = &project.core.store;
    assert_eq!(store.code_review(&project.conversation).unwrap(), None);
    assert!(project.findings(review).is_empty());
    assert!(
        store
            .code_review_skipped(review, "", 10)
            .unwrap()
            .is_empty()
    );
}
