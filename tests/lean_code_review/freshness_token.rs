//! What the token of a preview covers, and what a preview leaves alone.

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
    let (core, store) = (&project.core, &project.core.store);
    let token = || preview(&project).token.clone();
    let shown = token();

    finish_another_part(&project, &review);
    assert_eq!(token(), shown);
    let left = |id: &str| store.set_code_review_outcome(&review, id, Outcome::Left, "");
    left(&second.id).unwrap();
    assert_eq!(token(), shown);

    let second = [second.id];
    core.mark_review_findings(&review, &second, true).unwrap();
    let with_both = token();
    assert_ne!(with_both, shown);
    core.mark_review_findings(&review, &second, false).unwrap();
    assert_ne!(token(), with_both);

    let before_change = token();
    left(&first.id).unwrap();
    let changed = token();
    assert_ne!(changed, before_change);

    commit_index(&project.root, &["--allow-empty", "-m", "move"]);
    assert_ne!(token(), changed);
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
