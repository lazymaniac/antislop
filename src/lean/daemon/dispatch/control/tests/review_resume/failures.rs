use super::*;

#[test]
fn a_manual_review_that_errors_on_resume_is_retired_with_a_notice() {
    let (fixture, task, _) = held_manual_review();
    let mut broken = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    broken.base = Some("0".repeat(40));
    fixture.core.store.update_task(&broken).unwrap();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the failed review was not retired", || {
        claims(&fixture).is_empty()
            && notices(&fixture, "could not resume the manual snapshot review") > 0
    });
    settled(&fixture);
    assert_eq!(launches(&fixture).len(), 1);
    let named = "(manual snapshot review of task t1): could not resume the manual snapshot review";
    assert_eq!(notices(&fixture, named), 1);
}

#[test]
fn an_interrupted_review_that_cannot_be_resumed_raises_a_notice() {
    let (fixture, plan, request) = held_revision();
    fixture
        .core
        .store
        .db()
        .execute(
            "UPDATE plan_revision_jobs SET proposal='{}' WHERE id=?1",
            [&request],
        )
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    let named =
        format!("could not resume an interrupted review (plan revision review of plan {plan}): ");
    assert_eq!(notices(&fixture, &named), 1);
    assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 1);
    assert!(claims(&fixture).contains(&"revision_job".into()));
}

#[test]
fn a_proposal_review_that_cannot_be_resumed_names_its_plan() {
    let fixture = held_proposal();
    let plan = proposed_plan(&fixture);
    fixture
        .core
        .store
        .db()
        .execute(
            "UPDATE interruption_claims SET payload='{}' WHERE owner_kind='proposal'",
            [],
        )
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    let named = format!("could not resume the plan review of plan {plan}: ");
    wait_for("the failed plan review was not reported", || {
        notices(&fixture, &named) > 0
    });
    settled(&fixture);
}
