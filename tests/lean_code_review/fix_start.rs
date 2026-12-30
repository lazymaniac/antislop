//! Starting the fix of the marked findings in the session of their review.

#[path = "fix_start/plan.rs"]
mod plan;

use crate::common;
use crate::freshness::{marked, naming, preview};
use crate::project::{Project, commit, write};
use antislop::lean::code_review::Outcome;
use antislop::lean::store::ReviewFinding;
use antislop::lean::tasks::Team;
use serde_json::Value;

const FILES: [&str; 5] = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs", "src/e.rs"];

/// Five committed files, each named by one command finding.
fn five() -> Project {
    let places: Vec<String> = FILES.iter().map(|file| format!("{file}:1: bad")).collect();
    let places: Vec<&str> = places.iter().map(String::as_str).collect();
    let project = naming(&places);
    add_files(&project);
    project
}

fn add_files(project: &Project) {
    for file in FILES {
        write(&project.root, file, &format!("// {file}\n"));
    }
    commit(&project.root, "five");
}

fn in_files<'a>(files: &'a [&'a str]) -> impl Fn(&ReviewFinding) -> bool + 'a {
    move |finding| {
        let path = finding.path.as_deref().unwrap_or_default();
        finding.check.starts_with("cmd:") && files.contains(&path)
    }
}

/// What each part of the review came to, with the reason of one that did not
/// run, for example because git refused its checkout.
fn parts(project: &Project) -> String {
    let review = project.core.store.code_review(&project.conversation);
    let parts = review.unwrap().unwrap().parts.into_iter();
    let came_to = parts.map(|part| (part.kind, part.state, part.reason));
    format!("{:?}", came_to.collect::<Vec<_>>())
}

/// The command finding of `file`.
fn finding(project: &Project, review: &str, file: &str) -> ReviewFinding {
    let findings = project.findings(review).into_iter();
    let wanted = [file];
    let mut found = findings.filter(in_files(&wanted));
    let missing = || panic!("no finding of {file}: {}", parts(project));
    found.next().unwrap_or_else(missing)
}

pub fn fix(project: &Project, token: &str) -> antislop::Result<String> {
    let core = &project.core;
    core.fix_findings(&project.conversation, token, Team::SmallChange)
}

fn refused(project: &Project, token: &str) -> String {
    fix(project, token).unwrap_err().to_string()
}

fn sessions(project: &Project) -> usize {
    project.core.store.conversations().unwrap().len()
}

/// Whether the session was asked for nothing but its review.
fn is_unplanned(project: &Project) -> bool {
    let store = &project.core.store;
    let asked = store.messages_after(&project.conversation, 0).unwrap();
    asked.is_empty() && !store.workflow(&project.conversation).unwrap().planning()
}

fn scope(project: &Project, session: &str) -> String {
    project.core.store.workflow(session).unwrap().summary
}

/// The files of the five whose findings `scope` holds. The output of the
/// command is evidence of each of them, so only where a finding is counts.
fn named(scope: &str) -> Vec<&'static str> {
    let files = FILES.into_iter();
    let named = files.filter(|file| scope.contains(&format!("- at: {file}:1")));
    named.collect()
}

fn rigors(project: &Project, session: &str) -> Vec<Value> {
    let events = project.core.store.events_since(session, 0, 500).unwrap();
    let chosen = events
        .into_iter()
        .filter(|event| event.kind == "team_selected");
    chosen.map(|event| event.payload).collect()
}

#[test]
fn only_the_marked_findings_enter_the_confirmed_scope() {
    let project = five();
    let review = marked(&project, in_files(&["src/b.rs", "src/d.rs"]));
    let token = preview(&project).token.clone();

    let session = fix(&project, &token).unwrap();

    assert_eq!(session, project.conversation);
    assert_eq!(sessions(&project), 1);
    let confirmed = scope(&project, &session);
    assert_eq!(named(&confirmed), ["src/b.rs", "src/d.rs"], "{confirmed}");
    let number = finding(&project, &review, "src/b.rs").number;
    for part in [
        format!("F{number}"),
        "bad".into(),
        "ANTISLOP_REFERENCE_DATA".into(),
        "Change nothing beyond".into(),
    ] {
        assert!(confirmed.contains(&part), "{part}: {confirmed}");
    }
    assert!(project.core.store.workflow(&session).unwrap().planning());
    for file in ["src/a.rs", "src/c.rs", "src/e.rs"] {
        let other = finding(&project, &review, file);
        assert_eq!((other.marked, other.outcome), (false, None));
    }
    let chosen = rigors(&project, &session);
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0]["team"], "small-change");
    assert_eq!(chosen[0]["origin"], "user");
}

#[test]
fn nothing_marked_or_a_rigor_without_code_starts_nothing() {
    let project = five();
    let review = marked(&project, |_| false);
    let token = preview(&project).token.clone();
    assert!(refused(&project, &token).contains("no finding is marked"));

    let id = finding(&project, &review, "src/a.rs").id;
    project
        .core
        .mark_review_findings(&review, &[id], true)
        .unwrap();
    let token = preview(&project).token.clone();
    for team in [Team::CodeReview, Team::Research, Team::Document] {
        let core = &project.core;
        let error = core.fix_findings(&project.conversation, &token, team);
        assert!(
            error
                .unwrap_err()
                .to_string()
                .contains("a fix changes code")
        );
    }
    assert!(is_unplanned(&project));
}

#[test]
fn a_changed_mark_or_a_moved_main_needs_a_new_preview() {
    let project = five();
    let review = marked(&project, in_files(&["src/a.rs"]));
    assert!(refused(&project, "never-shown").contains("preview the fix again"));

    let before_mark = preview(&project).token.clone();
    let id = finding(&project, &review, "src/b.rs").id;
    project
        .core
        .mark_review_findings(&review, &[id], true)
        .unwrap();
    assert!(refused(&project, &before_mark).contains("preview the fix again"));

    let before_commit = preview(&project).token.clone();
    write(&project.root, "src/later.rs", "// later\n");
    commit(&project.root, "later");
    assert!(refused(&project, &before_commit).contains("preview the fix again"));
    assert!(is_unplanned(&project));
}

#[test]
fn a_finding_that_is_not_on_main_is_left_out_and_stays_marked() {
    let project = naming(&["src/a.rs:1: bad", "src/dirty.rs:1: bad"]);
    add_files(&project);
    write(&project.root, "src/dirty.rs", "fn uncommitted() {}\n");
    let review = marked(&project, in_files(&["src/dirty.rs"]));
    let token = preview(&project).token.clone();
    assert!(refused(&project, &token).contains("no marked finding can be fixed"));

    let id = finding(&project, &review, "src/a.rs").id;
    project
        .core
        .mark_review_findings(&review, &[id], true)
        .unwrap();
    let session = fix(&project, &preview(&project).token.clone()).unwrap();

    let left = finding(&project, &review, "src/dirty.rs");
    assert_eq!((left.marked, left.outcome), (true, None));
    let confirmed = scope(&project, &session);
    assert!(!confirmed.contains("- at: src/dirty.rs"), "{confirmed}");
    let note = format!(
        "Not included, because their code is not on `main`: F{}.",
        left.number
    );
    assert!(confirmed.contains(&note), "{confirmed}");
}

#[test]
fn a_command_that_ends_after_the_preview_leaves_the_token_valid() {
    let barrier = common::tempdir();
    let held = common::held_command(barrier.path());
    let fails = "printf 'src/long.rs:1: bad\\n'; exit 1".to_owned();
    let project = Project::with_commands(&[fails, held]);
    let release = common::ReleaseOnDrop(barrier.path().join("release"));
    let review = project.start(&project.resolved()).unwrap();
    let started = barrier.path().join("started");
    common::wait_until("the command starts", || started.exists());
    let id = finding(&project, &review, "src/long.rs").id;
    project
        .core
        .mark_review_findings(&review, &[id], true)
        .unwrap();
    let token = preview(&project).token.clone();

    drop(release);
    project.finished();

    fix(&project, &token).unwrap();
}

#[test]
fn a_second_fix_waits_until_the_first_is_done_or_cancelled() {
    let project = five();
    let review = marked(&project, in_files(&["src/a.rs", "src/b.rs"]));
    let core = &project.core;
    let session = fix(&project, &preview(&project).token.clone()).unwrap();

    let taken = ["src/a.rs", "src/b.rs"].map(|file| finding(&project, &review, file));
    for found in &taken {
        assert_eq!(
            (found.marked, found.outcome),
            (false, Some(Outcome::Waiting))
        );
        let again = [found.id.clone()];
        assert!(core.mark_review_findings(&review, &again, true).is_err());
    }
    let next = ["src/c.rs", "src/e.rs"].map(|file| finding(&project, &review, file).id);
    core.mark_review_findings(&review, &next, true).unwrap();
    let shown = preview(&project);
    assert_eq!((shown.findings.len(), shown.fixes), (2, 2));
    let open = "an earlier fix in this session is not finished";
    assert_eq!(refused(&project, &shown.token), open);
    assert_eq!(named(&scope(&project, &session)), ["src/a.rs", "src/b.rs"]);

    core.cancel(&session);
    common::wait_until("the session is idle", || core.is_idle(&session));

    assert_eq!(fix(&project, &shown.token).unwrap(), session);
    assert_eq!(named(&scope(&project, &session)), ["src/c.rs", "src/e.rs"]);
    let first = finding(&project, &review, "src/a.rs");
    assert_eq!(first.outcome, Some(Outcome::Left));
}
