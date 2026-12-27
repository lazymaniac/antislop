use super::super::superseded_reviews::{held_final_audit, recover};
use super::*;

/// Holds a writer task that a forced stop cut off.
fn held_writer() -> (Fixture, Task) {
    let mut tasks = vec![];
    let fixture = stop_in_review(fixture(Team::NoQualityGates), |fixture| {
        commit_source(fixture);
        tasks = start_planned(fixture, &[writer_spec("t1")]);
        record_worker_sessions(fixture, 1);
        None
    });
    (fixture, tasks.remove(0))
}

#[test]
fn a_task_that_fails_before_its_turn_leaves_no_attempt_claim() {
    let (fixture, task) = held_writer();
    assert_eq!(claims(&fixture), ["turn", "task"]);
    let project = root(&fixture).join("project");
    std::fs::rename(project.join(".git"), project.join("moved.git")).unwrap();

    release(&fixture);
    continue_session(&fixture);
    wait_for("the task did not fail", || {
        fixture.core.store.plan(&task.plan_id).unwrap()[0].status == "failed"
    });
    answered(&fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}

#[test]
fn a_restart_that_fails_the_held_task_leaves_no_attempt_claim() {
    let (fixture, task) = held_writer();
    let cli = root(&fixture).join("fake-codex");
    std::fs::rename(&cli, cli.with_extension("moved")).unwrap();

    let restarted = recover(&fixture, &task.plan_id, "t1", RecoveryAction::RestartAgent);
    assert!(restarted.is_err());
    continue_session(&fixture);
    settled(&fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}

/// A cancel that overtakes a restart ends a task as cancelled; a re-applied
/// delta can approve one without asking for its repair again.
#[test]
fn a_task_stopped_as_ended_leaves_no_attempt_claim() {
    for status in ["approved", "cancelled"] {
        let (fixture, mut task) = held_writer();
        let conversation = &fixture.conversation;
        fixture
            .core
            .stop(conversation, &mut task, status, None)
            .unwrap();
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

const UNSETTLED: &str = "could not settle the interrupted attempt of task t1: claims are locked";

fn lock_claims(fixture: &Fixture) {
    let lock = "CREATE TEMP TRIGGER locked BEFORE UPDATE ON interruption_claims
        BEGIN SELECT RAISE(ABORT, 'claims are locked'); END";
    fixture.core.store.db().execute(lock, []).unwrap();
}

#[test]
fn a_claim_that_cannot_be_settled_on_failure_is_reported() {
    let (fixture, mut task) = held_writer();
    lock_claims(&fixture);
    let error = Error::Invalid("setup failed".into());
    fixture.core.fail_scheduled_task(
        &fixture.conversation,
        &mut task,
        &error,
        &AtomicBool::new(false),
    );
    assert_eq!(notices(&fixture, UNSETTLED), 1);
    let announced = events(&fixture, "task");
    let failed = announced.iter().any(|task| task["status"] == "failed");
    assert!(failed, "{announced:?}");
}

/// The task is stored as approved by then, so its landing must go on.
#[test]
fn a_claim_that_cannot_be_settled_on_approval_is_reported() {
    let (fixture, mut task) = held_writer();
    lock_claims(&fixture);
    fixture
        .core
        .set_status(&fixture.conversation, &mut task, "approved")
        .unwrap();
    assert_eq!(notices(&fixture, UNSETTLED), 1);
}

#[test]
fn a_final_audit_that_cannot_be_settled_is_reported_with_its_plan() {
    let fixture = held_final_audit();
    let store = &fixture.core.store;
    let plan = store.accepted_plan(&fixture.conversation).unwrap().unwrap();
    let block = "UPDATE tasks SET status='cancelled'";
    store.db().execute(block, []).unwrap();
    lock_claims(&fixture);
    let tasks = store.plan(&plan).unwrap();
    fixture
        .core
        .drop_blocked_audit(&fixture.conversation, &tasks);
    let unsettled =
        format!("could not settle the interrupted final audit of plan {plan}: claims are locked");
    assert_eq!(notices(&fixture, &unsettled), 1);
}
