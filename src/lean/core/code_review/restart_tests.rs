//! A review over the end of the daemon: what a restart holds and what
//! continuing it runs.

mod cleanup;
mod pause;

use super::job::Dispatch;
use super::tests::{
    Fixture, NO_AGENT, commit_everything, held_review, passed, positions, recording,
};
use super::tests::{sorted, wait_until};
use crate::lean::code_review::Skipped;
use crate::lean::core::Startup;
use crate::lean::store::{CodeReview, PartKind, PartState, ReviewFinding, ReviewState};
use crate::lean::*;
use std::fs;
use std::panic;
use std::thread;
use std::time::Duration;

const RESTARTED: &str = "the daemon restarted while this review ran";

/// The daemon dies when a part of `kind` runs: the job ends there and saves
/// nothing more.
fn dying(kind: PartKind) -> Dispatch {
    Arc::new(move |job, part, _| {
        if part.kind != kind {
            return Ok(passed(part));
        }
        job.snapshot_checkout("head")?;
        panic::resume_unwind(Box::new("the daemon died"))
    })
}

/// A review that the end of the daemon cuts off at its first part of `kind`.
fn cut_off(fixture: &Fixture, kind: PartKind) -> String {
    let review = fixture.start(dying(kind)).unwrap();
    wait_until(|| !fixture.core.activity.review_running(&fixture.conversation));
    assert_eq!(fixture.read().state, ReviewState::Running);
    review
}

/// Closes the core and opens it again.
fn reopen(fixture: Fixture, startup: Startup) -> Fixture {
    let Fixture {
        _directory,
        project,
        core,
        conversation,
    } = fixture;
    let state = core.state.clone();
    let config = Config::clone(&core.config_snapshot());
    drop(core);
    let core = Core::open_with(&state, config, startup).unwrap();
    Fixture {
        _directory,
        project,
        core,
        conversation,
    }
}

fn paused(fixture: &Fixture) -> bool {
    fixture.core.store.paused(&fixture.conversation).unwrap()
}

/// Commits a file that a review has to skip.
fn add_binary_file(project: &Path) {
    fs::write(project.join("blob.bin"), [0, 1, 2, 0]).unwrap();
    commit_everything(project, "binary");
}

fn mark_first(fixture: &Fixture, review: &str) -> Vec<ReviewFinding> {
    let marked = [fixture.findings(review)[0].id.clone()];
    let store = &fixture.core.store;
    store
        .mark_code_review_findings(review, &marked, true)
        .unwrap();
    fixture.findings(review)
}

fn skipped(fixture: &Fixture, review: &str) -> Vec<Skipped> {
    let store = &fixture.core.store;
    store.code_review_skipped(review, "", 10).unwrap()
}

fn notices(fixture: &Fixture) -> Vec<String> {
    let store = &fixture.core.store;
    let events = store.events_since(&fixture.conversation, 0, 10_000);
    let notices = events.unwrap().into_iter();
    let notices = notices.filter(|event| event.kind == "notice");
    notices
        .filter_map(|event| event.payload["text"].as_str().map(str::to_owned))
        .collect()
}

/// The review is interrupted and its session is held with the notice.
fn assert_held(fixture: &Fixture) -> CodeReview {
    let held = fixture.read();
    assert_eq!(held.state, ReviewState::Interrupted);
    assert_eq!(held.reason.as_deref(), Some(RESTARTED));
    assert!(held.paused && paused(fixture));
    let notices = notices(fixture);
    let explained = notices
        .iter()
        .any(|text| text.contains("the daemon restarted while this session"));
    assert!(explained, "{notices:?}");
    for part in held
        .parts
        .iter()
        .filter(|part| part.state != PartState::Done)
    {
        let left = (part.state, part.reason.as_deref());
        assert_eq!(left, (PartState::Interrupted, Some(RESTARTED)));
    }
    held
}

fn assert_starts_nothing(fixture: &Fixture, held: &CodeReview) {
    thread::sleep(Duration::from_millis(500));
    let core = &fixture.core;
    assert!(!core.activity.review_running(&fixture.conversation));
    assert_eq!(&fixture.read(), held);
}

/// The parts that were done are untouched; the others have now run.
fn assert_only_missing_ran(held: &CodeReview, complete: &CodeReview) {
    assert_eq!(complete.state, ReviewState::Complete);
    let missing = positions(held, |part| part.state != PartState::Done);
    assert!(!missing.is_empty() && missing.len() < held.parts.len());
    for (before, after) in held.parts.iter().zip(&complete.parts) {
        if before.state == PartState::Done {
            assert_eq!(after, before);
        } else {
            assert_eq!(after.state, PartState::Failed);
            let reason = after.reason.as_deref().unwrap();
            assert!(reason.contains(NO_AGENT), "{reason}");
        }
    }
}

#[test]
fn a_restart_keeps_what_a_review_found_and_continuing_runs_only_the_rest() {
    let fixture = Fixture::new();
    add_binary_file(&fixture.project);
    let review = cut_off(&fixture, PartKind::Judged);
    let found = mark_first(&fixture, &review);
    let passed_over = skipped(&fixture, &review);
    assert!(found[0].marked && !passed_over.is_empty());

    let fixture = reopen(fixture, Startup::Hold);

    let held = assert_held(&fixture);
    assert_eq!(fixture.findings(&review), found);
    assert_eq!(skipped(&fixture, &review), passed_over);
    assert_starts_nothing(&fixture, &held);
    fixture.core.pause(&fixture.conversation, false).unwrap();
    assert_only_missing_ran(&held, &fixture.finished());
    assert_eq!(fixture.findings(&review), found);
}

#[test]
fn a_restart_after_the_last_part_still_lets_the_review_complete() {
    let fixture = Fixture::new();
    let (dispatch, _) = recording(None);
    let review = fixture.start(dispatch).unwrap();
    fixture.finished();
    // The daemon ended after the last part was saved and before the end was.
    let store = &fixture.core.store;
    store
        .set_code_review_state(&review, ReviewState::Running, None)
        .unwrap();

    let fixture = reopen(fixture, Startup::Hold);
    let held = assert_held(&fixture);
    fixture.core.pause(&fixture.conversation, false).unwrap();

    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    assert_eq!(complete.parts, held.parts);
    let notices = notices(&fixture);
    let failed = notices
        .iter()
        .any(|text| text.contains("could not continue"));
    assert!(!failed, "{notices:?}");
}

#[test]
fn a_session_is_held_when_only_a_command_was_in_progress() {
    let fixture = Fixture::new();
    cut_off(&fixture, PartKind::Command);

    let fixture = reopen(fixture, Startup::Hold);

    let held = assert_held(&fixture);
    let core = &fixture.core;
    let turns = core.store.last_turn(&fixture.conversation, ORCHESTRATOR);
    assert!(turns.unwrap().is_none());
    assert_starts_nothing(&fixture, &held);
}

/// `antislop stop --force` stops every job, which is no stop by the user.
#[test]
fn a_review_cut_off_by_a_forced_stop_is_held_and_can_be_continued() {
    let fixture = Fixture::new();
    held_review(&fixture);
    let (core, conversation) = (&fixture.core, &fixture.conversation);
    let turn = core
        .store
        .start_turn(conversation, "code-reviewer:9", "codex", 0, None);
    turn.unwrap();
    let stopped = core.state.join("stopped");
    fs::write(&stopped, []).unwrap();
    core.store.interrupt_running_turns().unwrap();
    core.cancel_for_shutdown(conversation);
    wait_until(|| !core.activity.review_running(conversation));
    assert_eq!(fixture.read().state, ReviewState::Running);
    // The next `antislop` removes it before it starts a daemon.
    fs::remove_file(stopped).unwrap();

    let fixture = reopen(fixture, Startup::Hold);

    let held = assert_held(&fixture);
    // The review runs the part of that turn again, so nothing else waits.
    let claims = fixture.core.store.pending_interruption_claims_all();
    assert!(claims.unwrap().is_empty());
    fixture.core.pause(&fixture.conversation, false).unwrap();
    assert_only_missing_ran(&held, &fixture.finished());
}

#[test]
fn a_stopped_review_stays_stopped() {
    let fixture = Fixture::new();
    let (review, _) = held_review(&fixture);
    fixture.core.stop_code_review(&review).unwrap();
    let stopped = fixture.finished();

    let fixture = reopen(fixture, Startup::Hold);

    assert!(!paused(&fixture));
    fixture.core.pause(&fixture.conversation, true).unwrap();
    fixture.core.pause(&fixture.conversation, false).unwrap();
    assert_starts_nothing(&fixture, &stopped);
}

#[test]
fn a_start_that_resumes_continues_the_review_at_once() {
    let fixture = Fixture::new();
    cut_off(&fixture, PartKind::Judged);

    let fixture = reopen(fixture, Startup::Resume);

    assert_eq!(fixture.finished().state, ReviewState::Complete);
    assert!(!paused(&fixture));
}

#[test]
fn continue_lifts_the_pause_of_a_restart_and_completes_the_review() {
    let fixture = Fixture::new();
    let review = cut_off(&fixture, PartKind::Judged);
    let fixture = reopen(fixture, Startup::Hold);
    let missing = positions(&fixture.read(), |part| part.state != PartState::Done);

    let (dispatch, ran) = recording(None);
    let core = &fixture.core;
    core.continue_code_review_with(&review, dispatch).unwrap();

    assert!(!paused(&fixture));
    assert_eq!(fixture.finished().state, ReviewState::Complete);
    assert_eq!(sorted(&ran), missing);
}

/// An accepted plan whose task is being worked on.
fn working_plan(fixture: &Fixture) -> String {
    let store = &fixture.core.store;
    let spec = json!({
        "id": "change", "title": "Change", "goal": "Change the file",
        "kind": "implementation", "change_kind": "code",
        "acceptance_criteria": [{"id": "C1", "text": "It is changed"}],
    });
    let mut task = store.add_plan(&fixture.conversation, &[spec]).unwrap();
    let plan = task.remove(0).plan_id;
    store.queue_plan(&fixture.conversation, &plan).unwrap();
    store.set_plan_status(&plan, "queued", "working").unwrap();
    plan
}

/// Continuing the review alone is refused, and nothing changes.
fn refused_to_continue(fixture: &Fixture, review: &str) -> String {
    let held = fixture.read();
    let (dispatch, ran) = recording(None);
    let core = &fixture.core;
    let refused = core.continue_code_review_with(review, dispatch);
    let reason = refused.unwrap_err().to_string();
    assert!(reason.contains("continue the session"), "{reason}");
    assert!(paused(fixture) && ran.lock().unwrap().is_empty());
    assert_starts_nothing(fixture, &held);
    reason
}

#[test]
fn continue_is_refused_while_the_session_also_holds_a_plan() {
    let fixture = Fixture::new();
    let plan = working_plan(&fixture);
    let review = cut_off(&fixture, PartKind::Judged);
    let fixture = reopen(fixture, Startup::Hold);

    let reason = refused_to_continue(&fixture, &review);

    assert!(reason.contains(&format!("plan {plan}")), "{reason}");
    let core = &fixture.core;
    assert!(!core.activity.plan_running(&fixture.conversation));
    let tasks = core.store.plan(&plan).unwrap();
    assert!(tasks.iter().all(|task| task.status == "queued"));
}

#[test]
fn continue_is_refused_while_the_session_also_holds_a_message() {
    let fixture = Fixture::new();
    let review = cut_off(&fixture, PartKind::Judged);
    let fixture = reopen(fixture, Startup::Hold);
    let store = &fixture.core.store;
    store
        .add_message(&fixture.conversation, "user", "what next?")
        .unwrap();

    let reason = refused_to_continue(&fixture, &review);

    assert!(reason.contains("unanswered messages"), "{reason}");
}
