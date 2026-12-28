//! The project's commands in a real review.

use crate::common;
use crate::project::Project;
use antislop::lean::code_review::{
    CheckResult, CheckStatus, Choices, FindingState, Origin, Scope, resolve,
};
use antislop::lean::store::{CodeReview, FindingDetail, ReviewState};
use std::fs;
use std::path::Path;

/// Fails on both sources, at HEAD as anywhere, naming one of them by its
/// absolute path in the checkout and the other in color.
const TWO_FILES: &str = "echo \"Diff in $PWD/src/long.rs:1:\"; \
     printf '\\033[31msrc/spaces.rs:1:4:\\033[0m bad\\nsrc/spaces.rs(1): again\\n'; exit 1";

/// The result of the check of `command`.
fn result<'a>(review: &'a CodeReview, command: &str) -> &'a CheckResult {
    let mut inventory = review.inventory.iter();
    let check = inventory.find(|check| check.text == command).unwrap();
    let mut results = review.results.iter();
    results.find(|result| result.check == check.id).unwrap()
}

/// The findings of the commands with their whole texts.
fn command_findings(project: &Project, review: &str) -> Vec<FindingDetail> {
    let store = &project.core.store;
    let findings = project.findings(review).into_iter();
    let commands = findings.filter(|finding| finding.origin == Origin::Command);
    commands
        .map(|finding| store.code_review_finding(review, &finding.id).unwrap())
        .collect()
}

fn reviewed(project: &Project, scope: &Scope) -> (CodeReview, Vec<FindingDetail>) {
    let resolved = resolve(&project.root, scope).unwrap();
    let core = &project.core;
    let review = core.start_code_review(
        &project.conversation,
        scope,
        &resolved,
        Choices::for_scope(scope),
    );
    let review = review.unwrap();
    let finished = project.finished();
    assert_eq!(finished.state, ReviewState::Complete);
    let findings = command_findings(project, &review);
    (finished, findings)
}

fn states(findings: &[FindingDetail]) -> Vec<(&str, usize, FindingState)> {
    let findings = findings.iter().map(|detail| &detail.finding);
    findings
        .map(|finding| {
            let path = finding.path.as_deref().unwrap();
            (path, finding.line.unwrap(), finding.state)
        })
        .collect()
}

/// The note of a failed command: its places, and the log with its output.
fn assert_places(result: &CheckResult, counted: &str) {
    let (told, log) = result.note.split_once("; log: ").unwrap();
    assert_eq!(told, counted);
    assert!(Path::new(log).is_file(), "{log}");
}

#[test]
fn a_failure_that_is_also_at_head_lists_its_places_in_and_outside_the_scope() {
    let project = Project::with_commands(&[TWO_FILES.into()]);
    let (review, findings) = reviewed(&project, &Scope::Project);

    let expected = [
        ("src/long.rs", 1, FindingState::Open),
        ("src/spaces.rs", 1, FindingState::Open),
    ];
    assert_eq!(states(&findings), expected);
    let result = result(&review, TWO_FILES);
    assert_eq!(result.status, CheckStatus::Failed);
    assert_places(result, "exit 1; places inside the scope: 2, outside: 0");
    let text = &findings[1].text;
    assert_eq!(text.problem, "src/spaces.rs:1:4: bad");
    assert!(text.evidence.contains("Diff in /"), "{}", text.evidence);
    assert!(!text.evidence.contains('\u{1b}'), "{}", text.evidence);
}

#[test]
fn a_review_of_one_file_runs_the_command_and_marks_the_other_place_as_outside() {
    let project = Project::with_commands(&[TWO_FILES.into()]);
    let scope = Scope::Paths(vec!["src/long.rs".into()]);
    let (review, findings) = reviewed(&project, &scope);

    let expected = [
        ("src/long.rs", 1, FindingState::Open),
        ("src/spaces.rs", 1, FindingState::Outside),
    ];
    assert_eq!(states(&findings), expected);
    let result = result(&review, TWO_FILES);
    assert_places(result, "exit 1; places inside the scope: 1, outside: 1");
}

/// A program that is not there, one a signal ends, a failure without a place
/// and one that passes and counts its runs.
fn unfinished_commands(tools: &Path) -> [String; 4] {
    let tools = tools.display();
    [
        format!("'{tools}/check'"),
        "echo dying; kill -TERM $$".into(),
        "echo broken; exit 3".into(),
        format!("echo run >> '{tools}/runs'"),
    ]
}

fn assert_not_reached(review: &CodeReview, command: &str, raw: &[&str]) {
    let result = result(review, command);
    assert_eq!(result.status, CheckStatus::NotReached, "{result:?}");
    for part in raw.iter().chain(&["log: ", "verification/logs/"]) {
        assert!(result.note.contains(part), "{part}: {}", result.note);
    }
}

fn assert_one_unplaced(findings: &[FindingDetail], command: &str) {
    let [detail] = findings else {
        panic!("one finding: {findings:?}");
    };
    assert_eq!(detail.finding.path, None);
    assert_eq!(detail.finding.state, FindingState::Open);
    let problem = &detail.text.problem;
    assert!(problem.contains(command), "{problem}");
    assert!(problem.contains("verification/logs/"), "{problem}");
    assert_eq!(detail.text.evidence, "broken");
}

fn install(program: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(program, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(program, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn continue_runs_what_was_not_reached_and_nothing_that_ran() {
    let tools = common::tempdir();
    let commands = unfinished_commands(tools.path());
    let [missing, killed, broken, counted] = &commands;
    let project = Project::with_commands(&commands);
    let (review, findings) = reviewed(&project, &Scope::Project);
    assert_not_reached(&review, missing, &["exit 127", "check"]);
    assert_not_reached(&review, killed, &["signal", "dying"]);
    assert_eq!(result(&review, broken).status, CheckStatus::Failed);
    assert_eq!(result(&review, counted).status, CheckStatus::Passed);
    assert_one_unplaced(&findings, broken);

    install(&tools.path().join("check"));
    project.core.continue_code_review(&review.id).unwrap();
    let continued = project.finished();

    assert_eq!(result(&continued, missing).status, CheckStatus::Passed);
    assert_not_reached(&continued, killed, &["signal"]);
    let runs = fs::read_to_string(tools.path().join("runs")).unwrap();
    assert_eq!(runs, "run\n");
    assert_one_unplaced(&command_findings(&project, &review.id), broken);
}

/// The process of the held command, once it runs.
fn held_process(directory: &Path) -> i32 {
    let mut pid = None;
    common::wait_until("the held command starts", || {
        let written = fs::read_to_string(directory.join("started"));
        pid = written.ok().and_then(|text| text.trim().parse().ok());
        pid.is_some()
    });
    pid.unwrap()
}

/// Whether any process of the group that `leader` started is left.
fn group_alive(leader: i32) -> bool {
    // SAFETY: signal 0 only asks whether the group exists.
    unsafe { libc::kill(-leader, 0) == 0 }
}

fn mark_all(project: &Project, review: &str) {
    let found = project.findings(review);
    assert!(!found.is_empty());
    let ids: Vec<String> = found.into_iter().map(|finding| finding.id).collect();
    let store = &project.core.store;
    store.mark_code_review_findings(review, &ids, true).unwrap();
    let marked = project.findings(review);
    assert!(marked.iter().all(|finding| finding.marked));
}

#[test]
fn stopping_a_review_ends_its_command_and_reaches_no_command_behind_it() {
    let held = common::tempdir();
    let _release = common::ReleaseOnDrop(held.path().join("release"));
    let second = format!("touch '{}'", held.path().join("second").display());
    let commands = [common::held_command(held.path()), second];
    let project = Project::with_commands(&commands);
    let review = project.start(&project.resolved()).unwrap();
    let process = held_process(held.path());
    assert!(group_alive(process));
    let running = project.core.store.review_head(&review).unwrap();
    assert_eq!(running.state, ReviewState::Running);
    mark_all(&project, &review);

    project.core.stop_code_review(&review).unwrap();
    let stopped = project.finished();

    assert_eq!(stopped.state, ReviewState::Stopped);
    for command in &commands {
        let result = result(&stopped, command);
        assert_eq!(result.status, CheckStatus::NotReached, "{result:?}");
        assert_eq!(result.note, "stopped by you");
    }
    common::wait_until("the command ends", || !group_alive(process));
    assert!(!held.path().join("second").exists());
}
