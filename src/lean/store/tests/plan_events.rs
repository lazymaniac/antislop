use super::*;
use crate::lean::store::mail_and_events::plan_events::{
    AUDIT_RECORDED, CODE_REVIEW_RECORDED, LANDING_REPORTED, NEWEST_PLAN_AUDIT, PLAN_PUBLISHED,
    PROPOSAL_UNPUBLISHED, QUEUED_AUDIT_RECORDED,
};
use crate::test_resources::{TestDir, tempdir};
use rusqlite::{params_from_iter, types::Null};
use serde_json::json;

#[path = "plan_events/open_assignments.rs"]
mod open_assignments;

fn fixture() -> (TestDir, Store, String, Task) {
    let dir = tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap().id;
    let task = planned_task(&store, &conversation);
    (dir, store, conversation, task)
}

fn planned_task(store: &Store, conversation: &str) -> Task {
    let spec = json!({"id":"work","title":"Work","acceptance_criteria":[{"id":"C1","text":"Done"}],
        "goal":"Do work","change_kind":"none","kind":"analysis"});
    store.add_plan(conversation, &[spec]).unwrap().remove(0)
}

fn record(store: &Store, conversation: &str, plan: &str, kind: &str, payload: &Value) -> u64 {
    store
        .append_event(conversation, None, Some(plan), kind, payload)
        .unwrap()
}

fn query_plan(store: &Store, sql: &str) -> String {
    let db = store.db();
    let mut statement = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let unbound = vec![Null; statement.parameter_count()];
    statement
        .query_map(params_from_iter(unbound), |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("; ")
}

#[test]
fn plan_scoped_event_lookups_search_the_plan_index() {
    let (_dir, store, _, _) = fixture();
    for sql in [
        LANDING_REPORTED,
        PLAN_PUBLISHED,
        NEWEST_PLAN_AUDIT,
        PROPOSAL_UNPUBLISHED,
        AUDIT_RECORDED,
        QUEUED_AUDIT_RECORDED,
        CODE_REVIEW_RECORDED,
    ] {
        let details = query_plan(&store, sql);
        assert!(
            details.contains("events_by_plan (conversation_id=? AND plan_id=?"),
            "{sql}: {details}"
        );
        assert!(!details.contains("SCAN events"), "{sql}: {details}");
        eprintln!("event lookup plan: {details}");
    }
}

#[test]
fn only_events_of_the_same_conversation_and_plan_report_a_landing_or_publication() {
    let (_dir, store, conversation, mut task) = fixture();
    task.result = Some("result".into());
    let other = store.create_conversation("/q").unwrap().id;
    let other_plan = planned_task(&store, &conversation).plan_id;
    let landing = json!({"id":"work","status":"approved","result":"result"});
    let reported = || {
        (
            store
                .landing_reported(&conversation, &task, "work")
                .unwrap(),
            store.plan_published(&conversation, &task.plan_id).unwrap(),
        )
    };
    for (owner, plan) in [(&conversation, &other_plan), (&other, &task.plan_id)] {
        record(&store, owner, plan, "integration", &landing);
        record(&store, owner, plan, "plan_proposed", &json!({}));
    }
    assert_eq!(reported(), (false, false));
    record(
        &store,
        &conversation,
        &task.plan_id,
        "integration",
        &landing,
    );
    record(
        &store,
        &conversation,
        &task.plan_id,
        "plan_proposed",
        &json!({}),
    );
    assert_eq!(reported(), (true, true));
}

#[test]
fn the_newest_audit_is_scoped_to_the_plan_or_the_conversation() {
    let (_dir, store, conversation, task) = fixture();
    let other = store.create_conversation("/q").unwrap().id;
    let other_plan = planned_task(&store, &conversation).plan_id;
    let newest = |plan: Option<&str>| {
        store
            .newest_audit_event(&conversation, plan)
            .unwrap()
            .map(|event| event.seq)
    };
    assert_eq!(newest(None), None);
    record(&store, &conversation, &task.plan_id, "audit", &json!({}));
    let own = record(&store, &conversation, &task.plan_id, "audit", &json!({}));
    let sibling = record(&store, &conversation, &other_plan, "audit", &json!({}));
    record(&store, &other, &task.plan_id, "audit", &json!({}));
    assert_eq!(newest(Some(&task.plan_id)), Some(own));
    assert_eq!(newest(None), Some(sibling));
}

fn complete_assignment(store: &Store, conversation: &str, task: &Task, kind: &str, owner: &str) {
    complete_with_payload(store, conversation, task, (kind, owner), None);
}

fn complete_with_payload(
    store: &Store,
    conversation: &str,
    task: &Task,
    assignment: (&str, &str),
    payload: Option<&str>,
) {
    let turn = start_assignment(store, conversation, task, assignment, payload);
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
}

fn start_assignment(
    store: &Store,
    conversation: &str,
    task: &Task,
    (kind, owner): (&str, &str),
    payload: Option<&str>,
) -> Turn {
    let role = match kind {
        "proposal" => "planner".into(),
        "code_review" => format!("code-review:{}", task.id),
        "manual_review" => format!("reviewer:{}", task.id),
        "repair" => format!("worker:{}", task.id),
        _ => "auditor".into(),
    };
    let assignment = WorkflowAssignment {
        owner_kind: kind.into(),
        owner_id: owner.into(),
        payload: payload.map(str::to_owned),
        request_key: None,
        binding: None,
    };
    store
        .start_turn_with_assignment(
            conversation,
            &role,
            "fixture",
            0,
            Some(&task.plan_id),
            Some(assignment),
            None,
        )
        .unwrap()
}

fn retains_completed_assignment(kind: &str, event_in_scope: bool) -> bool {
    let (_dir, store, conversation, task) = fixture();
    let (owner, event, payload) = match kind {
        "proposal" => (&task.plan_id, "plan_proposed", json!({})),
        "code_review" => (
            &task.id,
            "code_review",
            json!({"id":"work","status":"done"}),
        ),
        _ => (&task.plan_id, "audit", json!({})),
    };
    complete_assignment(&store, &conversation, &task, kind, owner);
    if event_in_scope {
        record(&store, &conversation, &task.plan_id, event, &payload);
    } else {
        let other = store.create_conversation("/q").unwrap().id;
        record(&store, &other, &task.plan_id, event, &payload);
        let other_plan = planned_task(&store, &conversation).plan_id;
        record(&store, &conversation, &other_plan, event, &payload);
    }
    store.interrupt_running_turns().unwrap();
    store
        .pending_workflow_interruption(kind, owner)
        .unwrap()
        .is_some()
}

#[test]
fn only_events_of_the_same_conversation_and_plan_apply_a_completed_assignment() {
    for kind in ["proposal", "audit", "queued_audit", "code_review"] {
        assert!(retains_completed_assignment(kind, false), "{kind}");
        assert!(!retains_completed_assignment(kind, true), "{kind}");
    }
}

#[test]
fn a_payload_is_loaded_only_for_the_claim_it_goes_into() {
    let (_dir, store, conversation, task) = fixture();
    let owner = ("proposal", task.plan_id.as_str());
    complete_with_payload(&store, &conversation, &task, owner, Some("draft"));
    store.interrupt_running_turns().unwrap();
    let claim = store
        .pending_workflow_interruption(owner.0, owner.1)
        .unwrap()
        .unwrap();
    assert_eq!(claim.payload.as_deref(), Some("draft"));

    // Loading the payload would now fail.
    store
        .db()
        .execute("UPDATE turn_assignments SET payload=X'00'", [])
        .unwrap();
    store.interrupt_running_turns().unwrap();
    record(
        &store,
        &conversation,
        &task.plan_id,
        "plan_proposed",
        &json!({}),
    );
    store.interrupt_running_turns().unwrap();
}
