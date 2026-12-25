//! A manual review restored after a daemon restart: fabricated as the earlier
//! daemon recorded it, then settled or left parked.

use super::super::recovery::{Parked, parked, settle_with};
use super::super::role_recovery::{recovery_failures, review_verdict_for};
use super::*;
use crate::lean::Startup;
use crate::lean::git;
use crate::lean::store::parked_turns::{Continuation, ParkPolicy};
use crate::lean::tasks::TaskContract;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Left {
    Verdict,
    Question,
    Failure,
}

/// The task and park as an earlier daemon's review left them.
fn interrupted() -> (Manual, String) {
    interrupted_on(Manual::new(false))
}

fn interrupted_on(manual: Manual) -> (Manual, String) {
    let store = &manual.harness.core.store;
    let snapshot = git::snapshot(&manual.project, git::CommitPurpose::ConflictSnapshot).unwrap();
    let mut task = manual.row();
    task.round = 1;
    task.status = status::REVIEWING.into();
    task.feedback = Some(json!({"round":1,"manual_review":{"round":1,"result":snapshot}}));
    task.result = Some(snapshot);
    store.update_task(&task).unwrap();
    store
        .mark_review_mail(&manual.harness.conversation, &task)
        .unwrap();
    let record = Parked {
        policy: ParkPolicy::TaskRound {
            task: task.id.clone(),
            round: 1,
        },
        continuation: Continuation::ManualReview {
            task: task.id.clone(),
            round: 1,
        },
        ..parked(&manual.reviewer())
    };
    let turn = manual.harness.running(&record, Some(&task.plan_id));
    manual.harness.park_record(&record, &turn, None);
    (manual, turn)
}

/// Ends the parked turn without applying what it left.
fn settle(manual: &Manual, turn: &str, left: Left) {
    let store = &manual.harness.core.store;
    let result = match left {
        Left::Verdict => {
            let spec: TaskContract = serde_json::from_value(manual.row().spec).unwrap();
            serde_json::from_str(&review_verdict_for(&spec, true, "Verified")).unwrap()
        }
        Left::Question => {
            let request = store
                .ask_agent_question(&manual.harness.conversation, turn, "side", "Which?")
                .unwrap();
            json!({"type":"needs_input","request":request,"checkpoint":"half read"})
        }
        Left::Failure => {
            let claim = store.claim_parked(turn).unwrap().unwrap();
            let failed = store::TurnStatus::Failed;
            store
                .finish_parked(turn, Some(&claim.token), failed, Some("exited"))
                .unwrap();
            return;
        }
    };
    settle_with(&manual.harness, turn, &result);
}

pub(super) fn settled(left: Left) -> Manual {
    settled_on(Manual::new(false), left)
}

pub(super) fn settled_on(manual: Manual, left: Left) -> Manual {
    let (manual, turn) = interrupted_on(manual);
    settle(&manual, &turn, left);
    manual
}

/// Restarts the daemon and waits until nothing is owed.
pub(super) fn restart(manual: &mut Manual, startup: Startup) {
    manual.harness.reopen(startup);
    applied(manual);
}

/// A second daemon start after one that applied nothing. A held daemon's
/// waiter cannot end inside this process, so the new one starts on a copy of
/// what a killed daemon leaves on disk, at the same path.
fn kill_and_hold(manual: &mut Manual) {
    let directory = manual.harness.directory.path();
    let (state, killed) = (directory.join("state"), directory.join("killed"));
    std::fs::rename(&state, &killed).unwrap();
    let copied = Command::new("cp")
        .arg("-R")
        .args([&killed, &state])
        .status()
        .unwrap();
    assert!(copied.success());
    let config = manual.harness.config.clone();
    manual.harness.core = Core::open_with(&state, config, Startup::Hold).unwrap();
}

fn applied(manual: &Manual) {
    until("nothing is owed", || manual.harness.owed() == 0);
    until("idle", || !manual.harness.core.busy());
    let failures = recovery_failures(&manual.harness);
    assert!(failures.is_empty(), "{failures:?}");
}

fn resume(manual: &Manual) {
    let conversation = &manual.harness.conversation;
    manual.harness.core.pause(conversation, false).unwrap();
    applied(manual);
}

fn worker_turns(manual: &Manual) -> usize {
    let role = format!("worker:{}", manual.task.id);
    usize::from(manual.harness.turn(&role).is_some())
}

fn assert_awaits_consent(manual: &Manual) {
    let row = manual.row();
    assert_eq!(row.status, status::NEEDS_USER, "{:?}", row.report);
    assert_eq!(row.verdict.unwrap()["approved"], true);
    assert_eq!(manual.outcomes().len(), 1);
    assert_eq!(worker_turns(manual), 0);
}

#[test]
fn parked_manual_review_settled_result_is_applied_once() {
    for left in [Left::Verdict, Left::Question, Left::Failure] {
        let mut manual = settled(left);
        for _ in 0..2 {
            restart(&mut manual, Startup::Resume);
            match left {
                Left::Verdict => assert_awaits_consent(&manual),
                Left::Question => assert_eq!(manual.row().status, status::WAITING),
                Left::Failure => assert_eq!(manual.row().status, status::FAILED),
            }
        }
        stop(&manual.harness);
    }
}

#[test]
fn parked_manual_review_settled_verdict_waits_through_held_restarts() {
    let mut manual = settled(Left::Verdict);
    manual.harness.reopen(Startup::Hold);
    assert_eq!(manual.row().status, status::QUEUED);
    kill_and_hold(&mut manual);
    assert_eq!(manual.row().status, status::QUEUED);
    assert_eq!(manual.harness.owed(), 1);
    resume(&manual);
    assert_awaits_consent(&manual);
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_stale_restored_snapshot_stores_no_verdict() {
    let mut manual = settled(Left::Verdict);
    std::fs::write(manual.project.join("base.txt"), "newer edit\n").unwrap();
    restart(&mut manual, Startup::Resume);
    let row = manual.row();
    assert_eq!(row.status, status::NEEDS_USER);
    assert!(row.verdict.is_none(), "{:?}", row.verdict);
    assert!(row.feedback.unwrap().get("manual_snapshot").is_none());
    assert_eq!(manual.outcomes(), [CHANGED]);
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_stale_restored_task_is_reported_once() {
    for change in ["generation", "round", "result", "status"] {
        let mut manual = settled(Left::Verdict);
        manual.harness.reopen(Startup::Hold);
        // Not `queued`, so the plan runner leaves the task alone once resumed.
        let mut row = manual.row();
        row.status = status::REVIEWING.into();
        take_over(&manual, row, change);
        let taken = manual.row();
        resume(&manual);
        let row = manual.row();
        assert_eq!(row.status, taken.status, "{change}");
        assert_eq!((row.round, row.result), (taken.round, taken.result));
        assert!(row.verdict.is_none(), "{change}");
        let outcomes = manual.outcomes();
        assert!(outcomes[0].contains("discarded"), "{change}: {outcomes:?}");
        manual.harness.reopen(Startup::Hold);
        assert_eq!(manual.harness.owed(), 0, "{change}");
        assert_eq!(manual.outcomes().len(), 1, "{change}");
        stop(&manual.harness);
    }
}

#[test]
fn parked_manual_review_restored_can_be_cancelled() {
    let (mut manual, turn) = interrupted();
    manual.harness.reopen(Startup::Resume);
    manual.recover(RecoveryAction::CancelTask).unwrap();
    applied(&manual);
    assert_eq!(manual.row().status, status::CANCELLED);
    assert_eq!(manual.harness.status(&manual.reviewer()), "cancelled");
    assert!(manual.harness.prompts().is_empty(), "{turn}");
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_restored_accepts_a_restart() {
    let (mut manual, _) = interrupted();
    manual.harness.reopen(Startup::Resume);
    let response = manual.recover(RecoveryAction::RestartAgent).unwrap();
    assert!(!response.notice.is_empty());
    until("the review is cancelled", || {
        manual.harness.status(&manual.reviewer()) == "cancelled"
    });
    until("idle", || !manual.harness.core.busy());
    assert!(manual.outcomes().is_empty());
    assert!(manual.row().verdict.is_none());
    stop(&manual.harness);
}
