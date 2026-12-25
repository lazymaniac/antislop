use super::superseded::{pending_claims, revise, spec, start_planned};
use super::*;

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
