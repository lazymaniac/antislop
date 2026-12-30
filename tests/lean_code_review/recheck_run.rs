//! When the checks of fixed findings run: next to a running, stopped or
//! complete review, over a restart, and again after they gave no answer.

use crate::common;
use crate::freshness::preview;
use crate::recheck::fixed;
use crate::recheck::fixture::{Fixture, solved};
use crate::support::contained_change;
use antislop::lean::Startup;
use antislop::lean::code_review::Outcome;
use antislop::lean::store::{CodeReview, PartState, ReviewState};
use rusqlite::Connection;
use serde_json::json;
use std::fs;
use std::thread;
use std::time::Duration;

const STOPPED: &str = "recheck stopped by you";
/// The findings of the fixture, by their place in [`Fixture::findings`].
const JUDGED: usize = 2;

fn review(fixture: &Fixture) -> CodeReview {
    let store = &fixture.project.core.store;
    let found = store.code_review(&fixture.project.conversation);
    found.unwrap().unwrap()
}

fn outcome(fixture: &Fixture, finding: usize) -> Option<Outcome> {
    fixture.outcomes()[finding].0
}

/// The revision of each finding, which every new outcome of it raises.
fn revisions(fixture: &Fixture) -> [u64; 3] {
    let store = &fixture.project.core.store;
    fixture.findings.each_ref().map(|finding| {
        let found = store.code_review_finding(&fixture.review, &finding.id);
        found.unwrap().finding.revision
    })
}

fn sessions(fixture: &Fixture) -> usize {
    fixture.project.core.store.conversations().unwrap().len()
}

fn waits_for_agents(fixture: &Fixture, agents: usize) {
    common::wait_until("the recheck agent starts", || fixture.rechecks() == agents);
}

fn continued(fixture: &Fixture) -> antislop::Result<()> {
    fixture.project.core.continue_code_review(&fixture.review)
}

fn refuses_to_continue(fixture: &Fixture) {
    let reason = continued(fixture).unwrap_err().to_string();
    assert_eq!(reason, "nothing is missing");
}

/// Starts a fix whose recheck agent waits.
fn holds_a_recheck(fixture: &Fixture) {
    fixture.set(".hold-recheck", "");
    let session = fixture.planned(contained_change());
    fixture.start(&session);
    waits_for_agents(fixture, 1);
}

/// A complete review whose other findings are checked already.
fn held_recheck() -> Fixture {
    let fixture = Fixture::new(solved());
    holds_a_recheck(&fixture);
    assert_eq!(outcome(&fixture, JUDGED), Some(Outcome::Checking));
    fixture
}

#[test]
fn a_fix_that_ends_during_a_review_is_checked_next_to_its_parts() {
    let fixture = Fixture::running(solved());

    let session = fixture.planned(contained_change());
    fixture.start(&session);

    fixture.wait_for_all(Outcome::Fixed);
    assert_eq!(review(&fixture).state, ReviewState::Running);
    fixture.unset(".hold-gate");
    let complete = fixture.project.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    let mut parts = complete.parts.iter();
    assert!(parts.all(|part| part.state == PartState::Done));
}

/// A review that was stopped while its gate agent ran; its findings stay
/// marked.
fn stopped_review() -> (Fixture, CodeReview) {
    let fixture = Fixture::running(solved());
    let core = &fixture.project.core;
    core.stop_code_review(&fixture.review).unwrap();
    let stopped = fixture.project.finished();
    assert_eq!(stopped.state, ReviewState::Stopped);
    fixture.unset(".hold-gate");
    (fixture, stopped)
}

/// The marked findings other than the judged one.
fn marked_others(fixture: &Fixture) -> Vec<String> {
    let found = fixture.project.findings(&fixture.review).into_iter();
    let others = found.filter(|one| one.marked && one.id != fixture.findings[JUDGED].id);
    others.map(|one| one.id).collect()
}

#[test]
fn a_stopped_review_is_rechecked_and_takes_another_fix_only_after_that() {
    let (fixture, stopped) = stopped_review();
    let core = &fixture.project.core;
    // The judged finding first; the job's last recheck waits at its agent.
    let others = marked_others(&fixture);
    core.mark_review_findings(&fixture.review, &others, false)
        .unwrap();
    fixture.set(".hold-recheck", "");
    let judged = json!({"src/judged.rs": solved()["src/judged.rs"]});
    fixture.set(".fix", &judged.to_string());
    fixed_until_checking(&fixture, JUDGED);
    waits_for_agents(&fixture, 1);
    core.mark_review_findings(&fixture.review, &others, true)
        .unwrap();
    let token = preview(&fixture.project).token.clone();
    let refused = core.fix_findings(&fixture.project.conversation, &token, contained_change());
    let refused = refused.unwrap_err().to_string();
    assert_eq!(refused, "an earlier fix in this session is not finished");
    fixture.unset(".hold-recheck");
    fixture.settled_as(JUDGED, Outcome::Fixed);
    fixture.set(".fix", &solved().to_string());
    let session = fixture.planned(contained_change());
    fixture.start(&session);

    fixture.wait_for_all(Outcome::Fixed);
    let after = fixture.project.finished();
    assert_eq!(after.state, ReviewState::Stopped);
    assert_eq!(after.parts, stopped.parts);
    assert_eq!(fixture.rechecks(), 1);
}

/// Fixes the marked findings and waits until `finding` is to be checked.
fn fixed_until_checking(fixture: &Fixture, finding: usize) {
    let session = fixture.planned(contained_change());
    fixture.start(&session);
    common::wait_until("the fix ends", || {
        outcome(fixture, finding) == Some(Outcome::Checking)
    });
}

#[test]
fn a_review_is_complete_once_its_parts_are_while_a_recheck_still_runs() {
    let fixture = Fixture::running(solved());
    holds_a_recheck(&fixture);

    fixture.unset(".hold-gate");

    completes_while_the_recheck_is_held(&fixture);
    // The checkouts of the parts are gone; the recheck still uses its own.
    assert!(fixture.checkouts().join("recheck").exists());
    assert!(!fixture.checkouts().join("gates").exists());
    let core = &fixture.project.core;
    core.stop_code_review(&fixture.review).unwrap();
    fixture.settled();
    let left = (Some(Outcome::Left), STOPPED.to_owned());
    assert_eq!(fixture.outcomes()[JUDGED], left);
    assert_eq!(review(&fixture).state, ReviewState::Complete);
}

fn completes_while_the_recheck_is_held(fixture: &Fixture) {
    common::wait_until("the parts finish", || {
        review(fixture).state == ReviewState::Complete
    });
    let mut parts = review(fixture).parts.into_iter();
    assert!(parts.all(|part| part.state == PartState::Done));
    assert_eq!(outcome(fixture, JUDGED), Some(Outcome::Checking));
}

/// Continues a stopped review next to the job that only checks its findings.
fn continues_beside_a_recheck(paused: bool) {
    let (fixture, _) = stopped_review();
    holds_a_recheck(&fixture);
    let core = &fixture.project.core;
    let conversation = &fixture.project.conversation;
    core.pause(conversation, paused).unwrap();

    continued(&fixture).unwrap();

    assert!(!core.store.paused(conversation).unwrap());
    completes_while_the_recheck_is_held(&fixture);
    fixture.unset(".hold-recheck");
    fixture.settled();
    assert!(fixture.all(Outcome::Fixed), "{:?}", fixture.outcomes());
}

#[test]
fn continue_runs_the_stopped_parts_next_to_a_running_recheck() {
    continues_beside_a_recheck(false);
}

#[test]
fn continue_lifts_the_pause_and_runs_the_stopped_parts_next_to_a_recheck() {
    continues_beside_a_recheck(true);
}

#[test]
fn a_paused_session_checks_nothing_until_it_is_continued() {
    let fixture = Fixture::new(solved());
    fixed(&fixture, contained_change());
    let conversation = fixture.project.conversation.clone();
    // As if the user had paused the session before the recheck began.
    let project = fixture.project.restart_after(|state| {
        let database = Connection::open(state.join("core.db")).unwrap();
        let waiting = "UPDATE code_review_findings SET outcome='checking',outcome_note=''
            WHERE outcome='fixed'";
        database.execute(waiting, []).unwrap();
        let paused = "INSERT INTO pauses(conversation_id) VALUES(?1)";
        database.execute(paused, [&conversation]).unwrap();
    });
    let fixture = Fixture { project, ..fixture };
    thread::sleep(Duration::from_millis(1500));
    assert!(fixture.all(Outcome::Checking), "{:?}", fixture.outcomes());

    let core = &fixture.project.core;
    core.pause(&conversation, false).unwrap();

    fixture.settled();
    assert!(fixture.all(Outcome::Fixed), "{:?}", fixture.outcomes());
}

/// Ends the daemon as a forced shutdown does while a recheck runs, and starts
/// it again with what was cut off held.
fn forced_restart(fixture: Fixture) -> Fixture {
    let conversation = fixture.project.conversation.clone();
    let stopped = fixture.project.directory.path().join("state/stopped");
    fs::write(&stopped, []).unwrap();
    fixture.project.core.cancel(&conversation);
    common::wait_until("the recheck ends", || {
        fixture.project.core.is_idle(&conversation)
    });
    let project = fixture.project.restart_with(Startup::Hold, |_| {
        fs::remove_file(&stopped).unwrap();
    });
    Fixture { project, ..fixture }
}

#[test]
fn a_restart_during_a_recheck_checks_only_the_missing_findings_on_continue() {
    let fixture = held_recheck();
    let [size, command, _] = revisions(&fixture);
    let conversation = fixture.project.conversation.clone();

    let fixture = forced_restart(fixture);

    let core = &fixture.project.core;
    assert!(core.store.paused(&conversation).unwrap());
    fixture.unset(".hold-recheck");
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(outcome(&fixture, JUDGED), Some(Outcome::Checking));
    assert_eq!(fixture.rechecks(), 1);

    core.pause(&conversation, false).unwrap();

    fixture.settled();
    assert!(fixture.all(Outcome::Fixed), "{:?}", fixture.outcomes());
    assert_eq!(revisions(&fixture)[..2], [size, command]);
    assert_eq!(fixture.rechecks(), 2);
}

/// Continues the review, whose judged finding is left, and expects that recheck
/// alone to run again and to find the problem gone.
fn repeats_the_judged_recheck(fixture: &Fixture) {
    let [size, command, _] = revisions(fixture);
    let before = (sessions(fixture), fixture.rechecks(), review(fixture));
    assert_eq!(before.2.unanswered, [fixture.findings[JUDGED].id.clone()]);
    fixture.set(".hold-recheck", "");

    continued(fixture).unwrap();

    waits_for_agents(fixture, before.1 + 1);
    let checking = (Some(Outcome::Checking), String::new());
    assert_eq!(fixture.outcomes()[JUDGED], checking);
    fixture.unset(".hold-recheck");
    fixture.settled();
    assert_eq!(outcome(fixture, JUDGED), Some(Outcome::Fixed));
    assert_eq!(revisions(fixture)[..2], [size, command]);
    assert_eq!(sessions(fixture), before.0);
    let after = review(fixture);
    assert_eq!(after.state, ReviewState::Complete);
    assert_eq!(after.parts, before.2.parts);
    refuses_to_continue(fixture);
}

#[test]
fn continue_repeats_a_recheck_whose_agent_failed() {
    let fixture = Fixture::new(solved());
    fixture.set(".fail-recheck", "");
    fixed(&fixture, contained_change());
    assert_eq!(outcome(&fixture, JUDGED), Some(Outcome::Left));
    fixture.unset(".fail-recheck");

    repeats_the_judged_recheck(&fixture);
}

#[test]
fn continue_repeats_a_recheck_that_was_stopped() {
    let fixture = held_recheck();
    let core = &fixture.project.core;

    core.stop_code_review(&fixture.review).unwrap();

    fixture.settled();
    let left = (Some(Outcome::Left), STOPPED.to_owned());
    assert_eq!(fixture.outcomes()[JUDGED], left);
    assert_eq!(review(&fixture).state, ReviewState::Complete);
    fixture.unset(".hold-recheck");
    repeats_the_judged_recheck(&fixture);
}

#[test]
fn a_finding_marked_again_is_not_rechecked_by_continue() {
    let fixture = Fixture::new(solved());
    fixture.set(".fail-recheck", "");
    fixed(&fixture, contained_change());
    let judged = [fixture.findings[JUDGED].id.clone()];

    let core = &fixture.project.core;
    core.mark_review_findings(&fixture.review, &judged, true)
        .unwrap();

    assert!(review(&fixture).unanswered.is_empty());
    refuses_to_continue(&fixture);
}
