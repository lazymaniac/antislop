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
    assert_eq!(
        notices(&fixture, "could not resume the manual snapshot review"),
        1
    );
}

#[test]
fn an_interrupted_review_that_cannot_be_resumed_raises_a_notice() {
    let (fixture, _, request) = held_revision();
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
    assert_eq!(
        notices(&fixture, "could not resume an interrupted review"),
        1
    );
    assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 1);
    assert!(claims(&fixture).contains(&"revision_job".into()));
}
