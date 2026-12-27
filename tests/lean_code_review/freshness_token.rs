//! What the token of a preview covers, and what a preview leaves alone.

use crate::common;
use crate::fix_start::fix;
use crate::freshness::{marked, naming, preview};
use crate::project::{Project, commit_index, run, write};
use antislop::lean::code_review::{FindingState, NewFinding, Origin, Outcome, Severity};
use antislop::lean::store::{PartDone, PartKind, ReviewFinding};
use std::fs;

/// A review with two findings of which the first is marked.
fn two_findings() -> (Project, String, [ReviewFinding; 2]) {
    let project = naming(&["src/long.rs:1: bad", "src/spaces.rs:1: bad"]);
    let review = marked(&project, |finding| {
        finding.check.starts_with("cmd:") && finding.path.as_deref() == Some("src/long.rs")
    });
    let findings = project.findings(&review).into_iter();
    let mut commands: Vec<_> = findings
        .filter(|finding| finding.check.starts_with("cmd:"))
        .collect();
    commands.sort_by_key(|finding| finding.number);
    let commands = commands.try_into().unwrap();
    (project, review, commands)
}

fn set_mark(project: &Project, review: &str, finding: &ReviewFinding, marked: bool) {
    let ids = [finding.id.clone()];
    let marking = project.core.mark_review_findings(review, &ids, marked);
    marking.unwrap();
}

fn outcome(project: &Project, review: &str, finding: &ReviewFinding) -> Option<Outcome> {
    let store = &project.core.store;
    let found = store.code_review_finding(review, &finding.id).unwrap();
    found.finding.outcome
}

/// Deletes a fix session, which leaves its findings unfixed.
fn delete(project: &Project, session: &str) {
    let core = &project.core;
    common::wait_until("the fix session is idle", || core.is_idle(session));
    core.delete_session(session, false).unwrap();
}

/// Another part of the review finishes with a finding of its own.
fn finish_another_part(project: &Project, review: &str) {
    let found = project.core.store.code_review(&project.conversation);
    let parts = found.unwrap().unwrap().parts.into_iter();
    let mut judged = parts.filter(|part| part.kind == PartKind::Judged);
    let part = judged.next().unwrap();
    let finding = NewFinding {
        check: part.checks[0].clone(),
        origin: Origin::Judged,
        severity: Severity::Low,
        state: FindingState::Open,
        path: None,
        line: None,
        end_line: None,
        function: None,
        problem: "later".into(),
        evidence: String::new(),
        suggestion: String::new(),
    };
    let done = PartDone {
        findings: vec![finding],
        ..PartDone::default()
    };
    let store = &project.core.store;
    store
        .finish_code_review_part(review, part.position, &done)
        .unwrap();
}

#[test]
fn the_token_covers_the_marked_findings_and_main_alone() {
    let (project, review, [first, second]) = two_findings();
    let token = || preview(&project).token.clone();
    let mark = |finding: &ReviewFinding, marked| set_mark(&project, &review, finding, marked);
    mark(&first, false);
    mark(&second, true);
    let session = fix(&project, &token()).unwrap();
    mark(&first, true);
    let shown = token();

    finish_another_part(&project, &review);
    assert_eq!(token(), shown);
    delete(&project, &session);
    assert_eq!(outcome(&project, &review, &second), Some(Outcome::Left));
    assert_eq!(token(), shown);

    mark(&second, true);
    let with_both = token();
    assert_ne!(with_both, shown);
    mark(&second, false);
    let with_first = token();
    assert_ne!(with_first, with_both);

    commit_index(&project.root, &["--allow-empty", "-m", "move"]);
    assert_ne!(token(), with_first);
}

#[test]
fn a_finding_marked_again_after_a_fix_needs_a_new_preview() {
    let (project, review, [first, _]) = two_findings();
    let before = preview(&project).token.clone();
    let session = fix(&project, &before).unwrap();
    delete(&project, &session);
    set_mark(&project, &review, &first, true);

    let refused = fix(&project, &before).unwrap_err().to_string();
    assert!(refused.contains("preview the fix again"), "{refused}");
    assert_ne!(preview(&project).token, before);
}

/// Git's view of the project and every mark of the review.
fn view_and_marks(project: &Project, review: &str) -> (Vec<String>, Vec<u8>, Vec<bool>) {
    let root = &project.root;
    let git = [
        &["status", "--porcelain", "--untracked-files=all"][..],
        &["rev-parse", "HEAD"],
        &["for-each-ref", "refs/heads"],
        &["diff"],
        &["diff", "--cached"],
    ];
    let mut seen: Vec<String> = git.iter().map(|args| run(root, args)).collect();
    seen.push(fs::read_to_string(root.join("src/new.rs")).unwrap());
    let index = fs::read(root.join(".git/index")).unwrap();
    let marks = project.findings(review).into_iter();
    (seen, index, marks.map(|finding| finding.marked).collect())
}

#[test]
fn a_preview_changes_neither_marks_nor_the_project() {
    let (project, review, _) = two_findings();
    write(&project.root, "src/long.rs", "fn staged() {}\n");
    run(&project.root, &["add", "src/long.rs"]);
    write(&project.root, "src/spaces.rs", "fn unstaged() {}\n");
    write(&project.root, "src/new.rs", "fn untracked() {}\n");
    let before = view_and_marks(&project, &review);

    preview(&project);

    assert_eq!(view_and_marks(&project, &review), before);
}
