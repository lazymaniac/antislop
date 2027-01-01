//! Fixing the marked findings in rounds, one fix after another.

use crate::common;
use crate::freshness::{naming, preview};
use crate::project::{commit, write};
use crate::recheck::fixture::{Fixture, solved};
use crate::support::contained_change;
use antislop::lean::code_review::{FixRounds, Outcome, ROUND, Scope};
use serde_json::json;
use std::thread;
use std::time::Duration;

/// The judged finding, by its place in [`Fixture::findings`].
const JUDGED: usize = 2;
/// Longer than the runtime takes between two looks at the rounds.
const A_FEW_LOOKS: Duration = Duration::from_millis(2500);

fn rounds(accept_plans: bool) -> FixRounds {
    FixRounds {
        agents: Some(contained_change()),
        accept_plans,
    }
}

fn start(fixture: &Fixture, accept_plans: bool) {
    let project = &fixture.project;
    let started = project
        .core
        .set_fix_rounds(&project.conversation, Some(&rounds(accept_plans)));
    started.unwrap();
}

/// Marks or unmarks every finding but the judged one.
fn mark_others(fixture: &Fixture, mark: bool) {
    let found = fixture.project.findings(&fixture.review).into_iter();
    let others = found.filter(|one| {
        one.id != fixture.findings[JUDGED].id
            && (one.check.starts_with("cmd:") || one.id == fixture.findings[0].id)
    });
    let ids: Vec<String> = others.map(|one| one.id).collect();
    let core = &fixture.project.core;
    core.mark_review_findings(&fixture.review, &ids, mark)
        .unwrap();
}

fn starts(fixture: &Fixture) -> usize {
    let session = &fixture.project.conversation;
    fixture.events(session, "code_review_fix_started").len()
}

fn notices(fixture: &Fixture) -> String {
    let notices = fixture.events(&fixture.project.conversation, "notice");
    let texts = notices.iter().filter_map(|notice| notice["text"].as_str());
    texts.collect::<Vec<_>>().join("\n")
}

/// What a step that was not reached is explained by.
fn told(fixture: &Fixture) -> String {
    let session = &fixture.project.conversation;
    let plan = fixture.project.core.store.latest_plan(session).unwrap();
    let tasks = plan
        .iter()
        .map(|task| format!("{} {}", task.status, task.spec["id"]));
    let tasks = tasks.collect::<Vec<_>>().join(", ");
    format!("{:?}; {tasks}; {}", fixture.outcomes(), notices(fixture))
}

fn reached(fixture: &Fixture, step: &str, done: impl Fn() -> bool) {
    common::wait_until_or(done, || format!("{step}: {}", told(fixture)));
}

#[test]
fn a_round_starts_by_itself_and_the_next_takes_what_was_marked_meanwhile() {
    let fixture = Fixture::new(solved());
    mark_others(&fixture, false);
    fixture.set(".hold-fix", "");

    start(&fixture, true);

    common::wait_until("the first round runs", || {
        fixture.outcomes()[JUDGED].0 == Some(Outcome::Fixing)
    });
    mark_others(&fixture, true);
    fixture.unset(".hold-fix");
    let outcome = |at: usize| fixture.outcomes()[at].0;
    let fixed = Some(Outcome::Fixed);
    reached(&fixture, "the first is fixed", || outcome(JUDGED) == fixed);
    reached(&fixture, "a second round", || starts(&fixture) == 2);
    reached(&fixture, "its fix is done", || {
        ![Some(Outcome::Waiting), Some(Outcome::Fixing)].contains(&outcome(0))
    });
    reached(&fixture, "all are fixed", || fixture.all(Outcome::Fixed));
    reached(&fixture, "the rounds end", || {
        notices(&fixture).contains("Every marked finding went through a fix")
    });
    // Nothing is fixed in rounds any more, so a new mark waits for the user.
    thread::sleep(A_FEW_LOOKS);
    assert_eq!(starts(&fixture), 2);
}

#[test]
fn a_plan_waits_for_the_user_unless_told_otherwise_and_a_cancel_ends_the_rounds() {
    let fixture = Fixture::new(solved());
    let (core, session) = (&fixture.project.core, &fixture.project.conversation);

    start(&fixture, false);

    common::wait_until("the plan is proposed", || {
        fixture.has_event(session, "plan_proposed") && core.is_idle(session)
    });
    thread::sleep(A_FEW_LOOKS);
    let plan = core.store.latest_plan(session).unwrap();
    assert!(plan.iter().all(|task| task.status == "proposed"));

    core.cancel(session);
    fixture.wait_for_all(Outcome::Left);
    mark_others(&fixture, true);
    thread::sleep(A_FEW_LOOKS);
    assert_eq!(starts(&fixture), 1);
}

#[test]
fn a_later_round_waits_for_a_plan_the_user_has_not_finished() {
    let fixture = Fixture::new(solved());
    let (core, session) = (&fixture.project.core, &fixture.project.conversation);
    mark_others(&fixture, false);
    // The first round stays open until the plan is there and more is marked.
    fixture.set(".hold-recheck", "");
    start(&fixture, true);
    common::wait_until("the first fix is checked", || fixture.rechecks() == 1);
    let task = json!({"id": "a", "title": "a", "goal": "a", "kind": "analysis",
        "change_kind": "none", "acceptance_criteria": [{"id": "C1", "text": "checked"}]});
    core.store.add_plan(session, &[task]).unwrap();
    mark_others(&fixture, true);
    fixture.unset(".hold-recheck");
    fixture.settled_as(JUDGED, Outcome::Fixed);

    thread::sleep(A_FEW_LOOKS);
    assert_eq!(starts(&fixture), 1);
}

#[test]
fn a_round_takes_no_more_findings_than_its_limit() {
    let files: Vec<String> = (0..=ROUND).map(|n| format!("f/{n:03}.rs")).collect();
    let places: Vec<String> = files.iter().map(|file| format!("{file}:1: x")).collect();
    let places: Vec<&str> = places.iter().map(String::as_str).collect();
    let project = naming(&places);
    for file in &files {
        write(&project.root, file, &format!("// {file}\n"));
    }
    commit(&project.root, "many");
    let (core, session) = (&project.core, &project.conversation);
    let review = project.review(&Scope::Project).unwrap();
    project.finished();
    let found = core.store.code_review_findings(&review, (0, 0), 2 * ROUND);
    let found = found.unwrap().into_iter();
    let found = found.filter(|one| one.check.starts_with("cmd:"));
    let ids: Vec<String> = found.map(|one| one.id).collect();
    core.mark_review_findings(&review, &ids, true).unwrap();
    let shown = preview(&project);
    assert_eq!((shown.fixes, shown.rounds), (ROUND + 1, 2));

    core.set_fix_rounds(session, Some(&rounds(false))).unwrap();

    let left = || core.store.fix_candidates(&review).unwrap();
    common::wait_until("the first round starts", || left().len() <= ROUND);
    let left: Vec<_> = left().into_iter().filter_map(|one| one.path).collect();
    assert_eq!(left, [files[ROUND].clone()]);
}
