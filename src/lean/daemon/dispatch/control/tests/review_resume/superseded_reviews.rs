use super::super::recovery_gaps::turn;
use super::superseded::{
    answered, assert_quiet_restart, pending_claims, revise, spec, start_planned,
};
use super::*;
use crate::lean::TaskRecoveryResponse;

fn replace_plan(fixture: &Fixture) {
    start_planned(fixture, &[spec("t3", "Replace")]);
}

fn review_claims(fixture: &Fixture) -> Vec<String> {
    pending_claims(fixture)
        .into_iter()
        .filter(|claim| {
            claim.owner_kind.ends_with("_review")
                || claim.role.as_deref().is_some_and(|role| {
                    role.starts_with("code-review:") || role.starts_with("reviewer:")
                })
        })
        .map(|claim| claim.owner_kind)
        .collect()
}

fn finish_code_review(fixture: &Fixture) {
    assert_eq!(review_claims(fixture), ["turn", "code_review"]);
    release(fixture);
    continue_session(fixture);
    wait_for("the code review did not finish", || {
        !finished_code_reviews(fixture).is_empty()
    });
    settled(fixture);
    continue_session(fixture);
    settled(fixture);
    assert_eq!(finished_code_reviews(fixture).len(), 1);
    let left = review_claims(fixture);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_held_code_review_survives_a_replaced_plan() {
    let (fixture, _, _) = held_code_review();
    replace_plan(&fixture);
    finish_code_review(&fixture);
    assert_eq!(notices(&fixture, "cannot be resumed"), 0);
}

#[test]
fn a_held_code_review_of_a_removed_task_still_finishes() {
    let (fixture, task, _) = held_code_review();
    let other = json!([spec("t2", "Inspect")]);
    revise(&fixture, &task.plan_id, other, &["t1"]).unwrap();
    finish_code_review(&fixture);
    assert_eq!(launches(&fixture)[..2], ["fresh", "resumed"]);
}

#[test]
fn a_held_manual_review_survives_a_replaced_plan() {
    let (fixture, task, head) = held_manual_review();
    let held = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    replace_plan(&fixture);
    assert_eq!(review_claims(&fixture), ["turn", "manual_review"]);
    release(&fixture);
    continue_session(&fixture);
    wait_for("the manual review did not finish", || {
        !events(&fixture, "task_recovery").is_empty()
    });
    settled(&fixture);
    let reviewed = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(reviewed.status, "needs_user");
    assert_eq!(reviewed.round, held.round);
    assert_eq!(reviewed.verdict.as_ref().unwrap()["approved"], true);
    assert_eq!(events(&fixture, "task_recovery").len(), 1);
    assert_eq!(git::head(&root(&fixture).join("project")).unwrap(), head);
    let left = review_claims(&fixture);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_held_manual_review_of_a_reset_task_is_retired_by_continuing() {
    let (fixture, task, _) = held_manual_review();
    let mut edited = task.spec.clone();
    edited["goal"] = json!("Change the source and its notes");
    revise(&fixture, &task.plan_id, json!([edited]), &[]).unwrap();
    assert_eq!(review_claims(&fixture), ["turn", "manual_review"]);
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(
        notices(&fixture, "no longer waiting for its manual snapshot review"),
        1
    );
    let left = review_claims(&fixture);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn retry_restart_and_cancel_still_settle_the_tasks_reviews() {
    for held in [held_code_review, held_manual_review] {
        let (fixture, task, _) = held();
        fixture
            .core
            .store
            .settle_task_interruptions(&task.id)
            .unwrap();
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

/// Stops a review of the user's request to `role` and restarts, held.
fn held_queued_review(role: &str) -> Fixture {
    stop_in_review(fixture(Team::NoQualityGates), |fixture| {
        request_review(fixture, role, "Check the approach");
        let conversation = &fixture.conversation;
        fixture.core.resume_agent_reviews(conversation).unwrap();
        record_running_session(fixture);
        None
    })
}

/// Plans while the session is held; the plan review reads the waiting request.
fn take_by_plan_review(fixture: &Fixture) {
    release(fixture);
    let cancel = Arc::new(AtomicBool::new(false));
    let run = start(fixture, Workflow::Proposal, &cancel);
    run.worker.unwrap().join().unwrap();
}

fn take_by_auditor_turn(fixture: &Fixture) {
    release(fixture);
    let store = &fixture.core.store;
    let conversation = &fixture.conversation;
    let asked = store.pending_mail(conversation, AUDITOR).unwrap();
    let turn = store
        .start_turn(conversation, AUDITOR, "codex", 0, None)
        .unwrap();
    store
        .mark_delivered(conversation, &[asked[0].id], &turn.id)
        .unwrap();
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
}

#[test]
fn a_held_queued_review_whose_request_another_turn_took_is_retired() {
    type Take = fn(&Fixture);
    let takers: [(&str, Take); 2] = [
        (PLAN_REVIEWER, take_by_plan_review),
        (AUDITOR, take_by_auditor_turn),
    ];
    for (role, take) in takers {
        let fixture = held_queued_review(role);
        take(&fixture);
        assert!(requests(&fixture, role).is_empty(), "{role}");
        continue_session(&fixture);
        settled(&fixture);
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
        assert_eq!(notices(&fixture, "Retired an interrupted review"), 1);
        assert_quiet_restart(fixture);
    }
}

/// An accepted, approved plan whose final audit a forced stop cut off.
pub(super) fn held_final_audit() -> Fixture {
    let fixture = fixture(Team::SmallChange);
    confirm_interview(&fixture);
    let plan = audited_plan(&fixture);
    fixture
        .core
        .store
        .db()
        .execute(
            "INSERT INTO plan_activations(plan_id,conversation_id) VALUES(?1,?2)",
            params![plan, fixture.conversation],
        )
        .unwrap();
    turn(&fixture, AUDITOR, 0, Some(&plan), "audit");
    force_stop(&fixture);
    restart(fixture)
}

#[test]
fn an_audit_the_rigor_no_longer_runs_leaves_no_claim() {
    let fixture = held_final_audit();
    assert_eq!(claims(&fixture), ["turn", "audit"]);
    let conversation = &fixture.conversation;
    fixture
        .core
        .select_rigor(conversation, Team::NoQualityGates, "the user's choice")
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the plan was not reported", || {
        !events(&fixture, "plan_report_published").is_empty()
    });
    settled(&fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}

/// A held final audit whose plan a revision then gave the task `added`.
fn held_audit_with_task(added: Value) -> (Fixture, String) {
    let fixture = held_final_audit();
    let conversation = &fixture.conversation;
    let plan = fixture.core.store.accepted_plan(conversation).unwrap();
    let plan = plan.unwrap();
    revise(&fixture, &plan, json!([added]), &[]).unwrap();
    (fixture, plan)
}

pub(super) fn recover(
    fixture: &Fixture,
    plan: &str,
    id: &str,
    action: RecoveryAction,
) -> Result<TaskRecoveryResponse> {
    let conversation = fixture.conversation.clone();
    let task = fixture.core.task(plan, id).unwrap();
    let token = fixture
        .core
        .task_freshness_token(&conversation, plan, &task.id)
        .unwrap();
    fixture.core.recover_task(TaskRecoveryRequest {
        conversation,
        plan: plan.into(),
        task: id.into(),
        action,
        consent_files: None,
        freshness_token: token,
        message: Some("Measure it again".into()),
    })
}

/// With `restarted`, no plan runner is active when the task is cancelled.
#[test]
fn a_cancelled_task_drops_the_held_audit_until_it_is_retried() {
    for restarted in [false, true] {
        let (mut fixture, plan) = held_audit_with_task(spec("t2", "Measure"));
        wait_entered(&fixture, 0);
        if restarted {
            force_stop(&fixture);
            wait_for("stopped work did not settle", || !fixture.core.busy());
            fixture = restart(fixture);
        }
        recover(&fixture, &plan, "t2", RecoveryAction::CancelTask).unwrap();
        release(&fixture);
        continue_session(&fixture);
        if restarted {
            settled(&fixture);
        } else {
            answered(&fixture);
        }
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
        let fixture = assert_quiet_restart(fixture);

        recover(&fixture, &plan, "t2", RecoveryAction::RetryWithGuidance).unwrap();
        wait_for("the retried plan was not audited", || {
            !events(&fixture, "audit").is_empty()
        });
        settled(&fixture);
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

/// The task is still runnable on continue, so only its runner sees it fail.
#[test]
fn a_held_audit_is_dropped_by_the_runner_whose_task_fails() {
    let (fixture, _) = held_audit_with_task(spec("t2", "Measure"));
    wait_entered(&fixture, 0);
    force_stop(&fixture);
    wait_for("stopped work did not settle", || !fixture.core.busy());
    let fixture = restart(fixture);
    // A CLI that fails while starting is started again, unless it rejects its
    // arguments.
    let broken = "#!/bin/sh\necho 'error: unknown option'\nsleep 1\nexit 1\n";
    std::fs::write(root(&fixture).join("fake-codex"), broken).unwrap();
    continue_session(&fixture);
    answered(&fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}

#[test]
fn a_failed_task_keeps_its_held_reviews() {
    for held in [held_code_review, held_manual_review] {
        let (fixture, mut task, _) = held();
        let before = review_claims(&fixture);
        let error = Error::Invalid("setup failed".into());
        fixture.core.fail_scheduled_task(
            &fixture.conversation,
            &mut task,
            &error,
            &AtomicBool::new(false),
        );
        assert_eq!(review_claims(&fixture), before);
    }
}

/// As after a stop between the change that blocked the plan and its runner.
#[test]
fn a_held_audit_of_a_blocked_plan_that_no_runner_will_finish_is_dropped() {
    let fixture = held_final_audit();
    let block = "UPDATE tasks SET status='cancelled'";
    fixture.core.store.db().execute(block, []).unwrap();
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}
