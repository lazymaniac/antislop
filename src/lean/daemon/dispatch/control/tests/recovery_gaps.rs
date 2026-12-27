use super::*;
use crate::lean::store::{Turn, WorkflowAssignment};
use crate::lean::turn_result::TurnResult;
use crate::lean::{AUDITOR, ORCHESTRATOR, PLAN_REVIEWER, PLANNER, TurnStatus};
use rusqlite::params;

pub(super) fn turn(
    fixture: &Fixture,
    role: &str,
    upto: u64,
    plan: Option<&str>,
    kind: &str,
) -> Turn {
    let assignment = (!kind.is_empty()).then(|| WorkflowAssignment {
        owner_kind: kind.into(),
        owner_id: plan.unwrap_or_default().into(),
        payload: Some("{}".into()),
        request_key: None,
        binding: None,
    });
    fixture
        .core
        .store
        .start_turn_with_assignment(
            &fixture.conversation,
            role,
            "codex",
            upto,
            plan,
            assignment,
            None,
        )
        .unwrap()
}

fn plan(fixture: &Fixture) -> (String, String) {
    let task = fixture
        .core
        .store
        .add_plan(&fixture.conversation, &[contract("Inspect")])
        .unwrap()
        .remove(0);
    (task.plan_id, task.id)
}

pub(super) fn pending(fixture: &Fixture) -> Vec<(String, Option<String>)> {
    fixture
        .core
        .store
        .pending_interruption_claims(&fixture.conversation)
        .unwrap()
        .into_iter()
        .map(|claim| (claim.owner_kind, claim.role))
        .collect()
}

#[test]
fn a_committed_orchestration_receipt_is_applied_once_without_rerunning_its_agent() {
    for role in [ORCHESTRATOR, PLANNER] {
        let fixture = fixture(Team::NoQualityGates);
        let core = &fixture.core;
        let conversation = &fixture.conversation;
        let message = core
            .store
            .add_message(conversation, "user", "what next?")
            .unwrap();
        let asked = turn(&fixture, role, message.seq, None, "");
        let reply: TurnResult =
            serde_json::from_value(json!({"type":"report","text":"the reply"})).unwrap();
        core.store.save_turn_result(&asked.id, &reply).unwrap();
        force_stop(&fixture);

        assert_eq!(pending(&fixture), [("turn".into(), Some(role.into()))]);
        let late: TurnResult =
            serde_json::from_value(json!({"type":"report","text":"late"})).unwrap();
        assert!(core.store.save_turn_result(&asked.id, &late).is_err());

        std::fs::remove_file(core.state.join("stopped")).unwrap();
        for _ in 0..2 {
            core.apply_committed_replies(conversation, &AtomicBool::new(false));
        }
        let posted: Vec<_> = core
            .store
            .messages_after(conversation, message.seq)
            .unwrap()
            .into_iter()
            .filter(|posted| posted.text == "the reply")
            .collect();
        assert_eq!(posted.len(), 1, "{role} {posted:?}");
        assert!(pending(&fixture).is_empty());
        assert_eq!(core.unanswered(conversation).unwrap(), None);
        assert!(!fixture.directory.path().join("entered").exists());
    }
}

#[test]
fn a_committed_reply_that_cannot_be_applied_names_its_turn() {
    let fixture = fixture(Team::NoQualityGates);
    let core = &fixture.core;
    let conversation = &fixture.conversation;
    let asked = turn(&fixture, PLANNER, 0, None, "");
    let reply: TurnResult =
        serde_json::from_value(json!({"type":"report","text":"the reply"})).unwrap();
    core.store.save_turn_result(&asked.id, &reply).unwrap();
    force_stop(&fixture);
    std::fs::remove_file(core.state.join("stopped")).unwrap();
    core.store
        .db()
        .execute("UPDATE agent_results SET result='{}'", [])
        .unwrap();

    core.apply_committed_replies(conversation, &AtomicBool::new(false));
    let events = core.store.events_since(conversation, 0, 100).unwrap();
    let named = format!("interrupted reply: planner turn {}: ", asked.id);
    assert!(
        events
            .iter()
            .any(|event| event.payload["text"].to_string().contains(&named)),
        "{events:?}"
    );
    assert_eq!(pending(&fixture).len(), 1);
}

#[test]
fn rejecting_the_plan_or_cancelling_the_task_leaves_nothing_to_recover() {
    {
        let fixture = fixture(Team::NoQualityGates);
        let core = &fixture.core;
        let (plan_id, _) = plan(&fixture);
        turn(&fixture, PLAN_REVIEWER, 0, Some(&plan_id), "proposal");
        core.store.interrupt_running_turns().unwrap();
        assert_eq!(pending(&fixture).len(), 2);
        std::fs::write(fixture.directory.path().join("release"), "").unwrap();
        core.reject_plan(&fixture.conversation, &plan_id, None)
            .unwrap();
        assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
        wait_for("orchestrator did not settle", || !core.busy());
    }

    let fixture = fixture(Team::NoQualityGates);
    let core = &fixture.core;
    let (plan_id, task) = plan(&fixture);
    turn(&fixture, &format!("worker:{task}"), 0, Some(&plan_id), "");
    core.store.interrupt_running_turns().unwrap();
    assert!(!pending(&fixture).is_empty());
    core.store.settle_task_interruptions(&task).unwrap();
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
}

#[test]
fn a_finished_repair_is_not_interrupted_work_whatever_became_of_its_task() {
    let fixture = fixture(Team::NoQualityGates);
    let core = &fixture.core;
    let (plan_id, task) = plan(&fixture);
    for status in ["failed", "skipped", "needs_user"] {
        let repair = core
            .store
            .start_turn_with_assignment(
                &fixture.conversation,
                &format!("worker:{task}"),
                "codex",
                0,
                Some(&plan_id),
                Some(WorkflowAssignment {
                    owner_kind: "repair".into(),
                    owner_id: task.clone(),
                    payload: None,
                    request_key: None,
                    binding: None,
                }),
                None,
            )
            .unwrap();
        core.store
            .finish_turn(&repair.id, TurnStatus::Done, None)
            .unwrap();
        core.store
            .db()
            .execute(
                "UPDATE tasks SET status=?2 WHERE id=?1",
                params![task, status],
            )
            .unwrap();
        core.store.interrupt_running_turns().unwrap();
        assert!(pending(&fixture).is_empty(), "{status}");
    }
}

#[test]
fn an_earlier_audit_does_not_settle_a_later_one() {
    let fixture = fixture(Team::SmallChange);
    let core = &fixture.core;
    let (plan_id, _) = plan(&fixture);
    core.store
        .append_event(
            &fixture.conversation,
            None,
            Some(&plan_id),
            "audit",
            &json!({"approved":false}),
        )
        .unwrap();
    let again = turn(&fixture, AUDITOR, 0, Some(&plan_id), "audit");
    core.store
        .finish_turn(&again.id, TurnStatus::Done, None)
        .unwrap();
    core.store.interrupt_running_turns().unwrap();
    assert!(
        core.store
            .pending_workflow_interruption("audit", &plan_id)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_committed_task_review_is_reused_by_the_held_task() {
    let fixture = fixture(Team::NoQualityGates);
    let core = &fixture.core;
    let (plan_id, task) = plan(&fixture);
    let reviewed = turn(&fixture, &format!("reviewer:{task}"), 0, Some(&plan_id), "");
    let review: TurnResult = serde_json::from_value(json!({
        "type":"review","report":"checked","verdict":{"approved":true,"findings":[]}
    }))
    .unwrap();
    core.store.save_turn_result(&reviewed.id, &review).unwrap();
    core.store
        .db()
        .execute("UPDATE tasks SET status='reviewing' WHERE id=?1", [&task])
        .unwrap();
    force_stop(&fixture);
    core.store.interrupt_unfinished_tasks().unwrap();
    let task = core.store.task_by_id(&task).unwrap().unwrap();
    let committed = core
        .store
        .load_attempt_recovery(&task)
        .unwrap()
        .reviewer_result
        .unwrap();
    assert_eq!(committed.turn_id, reviewed.id);
    assert_eq!(
        serde_json::from_str::<TurnResult>(&committed.result).unwrap(),
        review
    );
    assert_eq!(pending(&fixture).len(), 1);
    core.store
        .complete_committed_turn(&committed.turn_id, true)
        .unwrap();
    assert!(pending(&fixture).is_empty());
}

#[test]
fn a_queued_review_is_kept_apart_from_the_proposal() {
    let fixture = fixture(Team::NoQualityGates);
    let core = &fixture.core;
    let (plan_id, _) = plan(&fixture);
    turn(&fixture, PLAN_REVIEWER, 0, Some(&plan_id), "queued_review");
    core.store.interrupt_running_turns().unwrap();
    let claim = |kind| {
        core.store
            .pending_workflow_interruption(kind, &plan_id)
            .unwrap()
    };
    assert!(claim("queued_review").unwrap().payload.is_some());
    assert!(claim("proposal").is_none());
}
