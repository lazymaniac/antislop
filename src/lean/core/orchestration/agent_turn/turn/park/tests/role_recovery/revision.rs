//! A plan revision whose review was parked: the recovery of that review
//! resubmits it, so a restart starts it no second time.

use super::*;
use crate::lean::store::{PlanRevision, Task};

/// Leaves a revision of the plan of `task` under review, and returns its job.
fn revision_under_review(harness: &Harness, task: &Task) -> String {
    let store = &harness.core.store;
    let added = json!({
        "id": "added",
        "title": "Added",
        "goal": "List more inputs",
        "change_kind": "none",
        "kind": "analysis",
        "acceptance_criteria": [{"id": "C1", "text": "Done"}]
    });
    let revision = PlanRevision {
        plan: task.plan_id.clone(),
        base_revision: store.plan_revision(&task.plan_id).unwrap(),
        reason: "one more input".into(),
        scope: None,
        tasks: vec![serde_json::from_value(added).unwrap()],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: vec![],
    };
    store
        .reserve_revision_job(&harness.conversation, "revision-key", &revision)
        .unwrap()
        .0
}

fn park_plan_review(harness: &Harness, plan: &str) -> String {
    let record = Parked {
        continuation: Continuation::PlanReview { plan: plan.into() },
        ..parked(PLAN_REVIEWER)
    };
    park_turn(harness, Some(plan), &record)
}

/// A recovered review of a plan revision goes back to the revision that asked
/// for it, which applies it once without a second review.
#[test]
fn parked_role_recovery_applies_a_reviewed_plan_revision_once() {
    for startup in [Startup::Resume, Startup::Hold] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let task = harness.accepted_task();
        let base = harness.core.store.plan_revision(&task.plan_id).unwrap();
        revision_under_review(&harness, &task);
        let turn = park_plan_review(&harness, &task.plan_id);
        settle_with(&harness, &turn, &approval("the revision is sound"));

        harness.reopen(startup);
        if startup == Startup::Hold {
            harness.core.pause(&harness.conversation, false).unwrap();
        }
        until("the revision applies", || {
            let tasks = harness.core.store.plan(&task.plan_id).unwrap();
            tasks.iter().any(|task| task.spec["id"] == "added")
        });
        until("no continuations are owed", || harness.owed() == 0);
        let reviews = count_turns(&harness.core, &harness.conversation, PLAN_REVIEWER);
        let revised = harness.core.store.plan_revision(&task.plan_id).unwrap();
        assert_eq!((reviews, revised), (1, base + 1));
        stop(&harness);
    }
}

/// Only the parked review of the revision's own plan resubmits it.
#[test]
fn parked_role_recovery_holds_only_the_revision_of_the_reviewed_plan() {
    for (own_plan, state) in [(true, "interrupted"), (false, "reviewing")] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let task = harness.accepted_task();
        let job = revision_under_review(&harness, &task);
        let reviewed = if own_plan {
            task.plan_id.clone()
        } else {
            harness.task("Other plan")[0].plan_id.clone()
        };
        park_plan_review(&harness, &reviewed);

        harness.reopen(Startup::Resume);
        assert_eq!(
            harness.core.store.revision_job(&job).unwrap()["state"],
            state
        );
        stop(&harness);
    }
}
