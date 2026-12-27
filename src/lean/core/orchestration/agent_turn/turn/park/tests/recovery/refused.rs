//! A parked turn whose CLI refuses its session after the state was renamed.

use super::*;
use crate::lean::RecoveryAction;
use crate::lean::git;

const UNCOMMITTED: &str = "half-finished work";
const CHECKOUT: &str = "scratch/parked";
const REFUSAL: &str = "No conversation found with session ID: original-session";

/// A checkout with uncommitted work below the state directory.
fn checkout_below(state: &Path) -> PathBuf {
    let checkout = state.join(CHECKOUT);
    std::fs::create_dir_all(&checkout).unwrap();
    git::ok(&checkout, &["init", "-q"]).unwrap();
    std::fs::write(checkout.join("work.txt"), UNCOMMITTED).unwrap();
    checkout
}

/// Parks the worker of `task` in `checkout`.
fn park_in(harness: &Harness, task: &store::Task, checkout: PathBuf) -> (Parked, String) {
    let base = Parked {
        cwd: Some(checkout),
        ..parked("")
    };
    harness.park_worker(task, base)
}

/// A task whose plan nobody accepted, so a finished worker starts nothing more.
fn idle_task(harness: &Harness) -> store::Task {
    harness.task("held").remove(0)
}

/// Renames the state below the parked turn and lets it wake.
fn wake_renamed(harness: &mut Harness, record: &Parked) {
    harness.reopen_renamed(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 200);
}

/// Lets the CLI fail until it was started again, then expects the turn to
/// finish.
fn assert_retried_until_removed(harness: &Harness, turn: &str, failure: &str) {
    until("the start is retried", || {
        harness.count("planning_progress") > 0
    });
    std::fs::remove_file(harness.file(failure)).unwrap();
    assert_eq!(harness.settled(turn), store::TurnStatus::Done);
    assert!(harness.core.store.launches(turn).unwrap().len() > 1);
    let finished = harness.core.store.turn_by_id(turn).unwrap().unwrap();
    assert_eq!(finished.error, None);
}

/// The turn failed after one start, saying what happened to its directory,
/// which was at `former` and is now at `below` the state.
fn assert_refused(harness: &Harness, turn: &str, former: &Path, below: &str) -> String {
    assert_eq!(harness.settled(turn), store::TurnStatus::Failed);
    let finished = harness.core.store.turn_by_id(turn).unwrap().unwrap();
    let error = finished.error.unwrap();
    let current = harness.core.state.join(below);
    for part in [
        REFUSAL,
        &format!("{} is now {}", former.display(), current.display()),
        "The work in the directory is kept",
        "retrying starts a new session",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    assert_eq!(harness.core.store.launches(turn).unwrap().len(), 1);
    assert_eq!(harness.count("planning_progress"), 0);
    error
}

fn assert_work_kept(checkout: &Path) {
    let work = std::fs::read_to_string(checkout.join("work.txt")).unwrap();
    assert_eq!(work, UNCOMMITTED);
    let status = git::ok(checkout, &["status", "--porcelain"]).unwrap();
    assert_eq!(status, "?? work.txt");
}

/// The task stopped with `reason`, and the user can retry it.
fn assert_stopped_and_retried(harness: &Harness, task: &store::Task, reason: &str) {
    let row = || harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    until("the task stops", || row().status == "failed");
    let feedback = row().feedback.unwrap();
    let recorded = feedback["current_reason"].as_str().unwrap();
    assert!(recorded.contains(reason), "{recorded}");
    let store = &harness.core.store;
    // A paused conversation keeps the retried task from starting a CLI.
    store.set_paused(&harness.conversation, true).unwrap();
    let request = harness.recovery_request(&row(), RecoveryAction::RetryWithGuidance);
    let response = harness.core.recover_task(request).unwrap();
    assert_eq!(response.status, "queued");
}

#[test]
fn parked_recovery_refused_session_of_a_moved_directory_stops_the_task() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let task = harness.accepted_task();
    let former = checkout_below(&harness.core.state);
    let (record, turn) = park_in(&harness, &task, former.clone());
    harness.put(".require_used_resume", "");
    wake_renamed(&mut harness, &record);
    let error = assert_refused(&harness, &turn, &former, CHECKOUT);
    assert_work_kept(&harness.core.state.join(CHECKOUT));
    let store = &harness.core.store;
    let session = store.last_session(&harness.conversation, &record.role, "claude");
    assert_eq!(session.unwrap(), None, "a retry starts a new session");
    assert_stopped_and_retried(&harness, &task, &error);
}

#[test]
fn parked_recovery_refused_start_of_another_kind_is_retried_after_a_move() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let checkout = checkout_below(&harness.core.state);
    let (record, turn) = park_in(&harness, &idle_task(&harness), checkout);
    harness.put(".reframed", "");
    harness.put(".fail_fresh", "error: temporary start failure\n");
    wake_renamed(&mut harness, &record);
    assert_retried_until_removed(&harness, &turn, ".fail_fresh");
}

#[test]
fn parked_recovery_refused_session_of_an_unmoved_directory_is_retried() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let session = harness.core.state.join("sessions/original.jsonl");
    let base = Parked {
        session: Some(session.to_str().unwrap().into()),
        ..parked("")
    };
    let (record, turn) = harness.park_worker(&idle_task(&harness), base);
    harness.put(".require_used_resume", "");
    wake_renamed(&mut harness, &record);
    // The moved session file alone writes the row of a moved turn.
    until("the start is retried", || {
        harness.count("planning_progress") > 0
    });
    assert!(harness.core.store.turn_moved_from(&turn).unwrap().is_some());
    assert_retried_until_removed(&harness, &turn, ".require_used_resume");
}

#[test]
fn parked_recovery_refused_session_keeps_the_message_below_a_long_screen() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let below = format!("{}/parked", "deep".repeat(50));
    let former = harness.core.state.join(&below);
    std::fs::create_dir_all(&former).unwrap();
    let (record, turn) = park_in(&harness, &idle_task(&harness), former.clone());
    let warnings = format!("startup warning: {}\n", "w".repeat(100)).repeat(11);
    harness.put(".reframed", "");
    harness.put(".fail_fresh", &format!("{warnings}{REFUSAL}\n"));
    wake_renamed(&mut harness, &record);
    assert_refused(&harness, &turn, &former, &below);
}

#[test]
fn parked_recovery_refused_session_found_while_parked_ends_the_turn() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let former = checkout_below(&harness.core.state);
    let base = Parked {
        session: None,
        cwd: Some(former.clone()),
        ..parked("")
    };
    let (record, turn) = harness.park_worker(&idle_task(&harness), base);
    let found = LaunchEvidence {
        invocation: "earlier".into(),
        metadata: vec!["session:original-session".into()],
        ..LaunchEvidence::default()
    };
    insert_launch(&harness, &turn, &found);
    harness.put(".require_used_resume", "");
    wake_renamed(&mut harness, &record);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Failed);
    let finished = harness.core.store.turn_by_id(&turn).unwrap().unwrap();
    let error = finished.error.unwrap();
    assert!(error.contains(REFUSAL), "{error}");
    let current = harness.core.state.join(CHECKOUT);
    let moved = format!("{} is now {}", former.display(), current.display());
    assert!(error.contains(&moved), "{error}");
    assert_eq!(harness.count("planning_progress"), 0);
}
