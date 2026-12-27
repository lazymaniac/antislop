use super::*;
use crate::lean::store::sessions_and_plans::recovery::completed_assignments::{
    CLOSE_UNEXAMINED, OPEN_ASSIGNMENTS,
};
use crate::lean::turn_result::TurnResult;

fn pass(store: &Store) {
    store.interrupt_running_turns().unwrap();
}

fn execute(store: &Store, sql: &str, values: &[&str]) {
    store.db().execute(sql, params_from_iter(values)).unwrap();
}

fn open_owners(store: &Store) -> Vec<String> {
    let db = store.db();
    let mut statement = db
        .prepare("SELECT owner_id FROM turn_assignments WHERE closed=0 ORDER BY owner_id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn claimed(store: &Store, kind: &str, owner: &str) -> bool {
    let claim = store.pending_workflow_interruption(kind, owner);
    claim.unwrap().is_some()
}

#[test]
fn open_assignments_are_selected_through_their_partial_index() {
    let (_dir, store, _, _) = fixture();
    for sql in [CLOSE_UNEXAMINED, OPEN_ASSIGNMENTS] {
        let details = query_plan(&store, sql);
        let mut scans = details.split("; ").filter(|step| step.starts_with("SCAN"));
        assert!(
            details.contains("turn_assignments_open")
                && scans.all(|step| step.contains("turn_assignments_open")),
            "{sql}: {details}"
        );
        eprintln!("assignment plan: {details}");
    }
}

/// One assignment per way of needing no further check, and two that still do,
/// each owned by the name of its case.
fn every_kind_of_assignment(store: &Store, conversation: &str, task: &Task) {
    let start = |kind, owner| start_assignment(store, conversation, task, (kind, owner), None);
    let finish = |kind, owner, status| {
        let turn = start(kind, owner);
        store.finish_turn(&turn.id, status, None).unwrap();
        turn.id
    };
    for owner in ["applied", "cancelled-owner", "settled", "unapplied"] {
        finish("audit", owner, TurnStatus::Done);
    }
    record(store, conversation, "applied", "audit", &json!({}));
    let cancelled = finish("audit", "cancelled-turn", TurnStatus::Done);
    for (kind, owner) in [("audit", "cancelled-owner"), ("turn", cancelled.as_str())] {
        let sql = "INSERT INTO workflow_cancellations VALUES(?1,?2,?3,0)";
        execute(store, sql, &[kind, owner, conversation]);
    }
    finish("audit", "failed", TurnStatus::Failed);
    let parked = finish("audit", "parked", TurnStatus::Done);
    let sql = "INSERT INTO parked_turns(turn_id,conversation_id,role,stage,raw_line,raw_screen,
                   attempts,context,updated_ms)
               VALUES(?1,?2,'auditor','settled','','',1,'{}',0)";
    execute(store, sql, &[&parked, conversation]);
    finish("task", "task", TurnStatus::Done);
    finish("revision_job", "revision", TurnStatus::Done);
    start("audit", "running");
}

#[test]
fn a_pass_closes_every_assignment_that_needs_no_further_check() {
    let (_dir, store, conversation, task) = fixture();
    every_kind_of_assignment(&store, &conversation, &task);
    pass(&store);
    // The pass itself ends the running turn; the next one closes it.
    assert_eq!(open_owners(&store), ["running", "settled", "unapplied"]);
    store
        .settle_workflow_interruption("audit", "settled")
        .unwrap();
    pass(&store);
    assert_eq!(open_owners(&store), ["unapplied"]);

    // A closed result stays closed when its cancellation is cleared.
    execute(&store, "DELETE FROM workflow_cancellations", &[]);
    pass(&store);
    for owner in ["applied", "cancelled-owner", "cancelled-turn"] {
        assert!(!claimed(&store, "audit", owner), "{owner}");
    }
    assert!(claimed(&store, "audit", "unapplied"));
}

/// A finished turn of `kind` whose result nothing has applied yet.
fn finish_unapplied(store: &Store, conversation: &str, task: &Task, kind: &str) -> String {
    let sql = "UPDATE tasks SET status='needs_user',feedback=json_object(
                   'manual_review',json_object('round',round),'repair',json_object('after',0))
               WHERE id=?1";
    // A proposal is unpublished only while its tasks are still proposed.
    if matches!(kind, "manual_review" | "repair") {
        execute(store, sql, &[&task.id]);
    }
    let owner = match kind {
        "proposal" | "audit" | "queued_audit" => &task.plan_id,
        _ => &task.id,
    };
    complete_assignment(store, conversation, task, kind, owner);
    owner.clone()
}

fn apply(store: &Store, conversation: &str, task: &Task, kind: &str) {
    let event = |name, payload| {
        record(store, conversation, &task.plan_id, name, &payload);
    };
    let update = |sql| execute(store, sql, &[&task.id]);
    match kind {
        "proposal" => event("plan_proposed", json!({})),
        "code_review" => event("code_review", json!({"id":"work","status":"done"})),
        "manual_review" => update("UPDATE tasks SET status='approved' WHERE id=?1"),
        "repair" => update(
            "UPDATE tasks SET feedback=json_set(feedback,'$.repair.after',1000000) WHERE id=?1",
        ),
        _ => event("audit", json!({})),
    }
}

fn disposition(store: &Store, kind: &str) -> String {
    store
        .db()
        .query_row(
            "SELECT disposition FROM interruption_claims WHERE owner_kind=?1",
            [kind],
            |row| row.get(0),
        )
        .expect(kind)
}

fn set_disposition(store: &Store, kind: &str, value: &str) {
    let sql = "UPDATE interruption_claims SET disposition=?2 WHERE owner_kind=?1";
    execute(store, sql, &[kind, value]);
}

fn assert_open(store: &Store, kind: &str, owner: &str, value: &str) {
    pass(store);
    assert_eq!(disposition(store, kind), value, "{kind}");
    assert_eq!(open_owners(store), [owner], "{kind}");
}

#[test]
fn an_unapplied_result_is_claimed_and_stays_open_until_it_is_applied() {
    // The pass settles the claim of some kinds itself; resuming settles the rest.
    for (kind, settled) in [
        ("proposal", "pending"),
        ("audit", "pending"),
        ("queued_audit", "settled"),
        ("code_review", "settled"),
        ("manual_review", "settled"),
        ("repair", "pending"),
    ] {
        let (_dir, store, conversation, task) = fixture();
        let owner = finish_unapplied(&store, &conversation, &task, kind);
        assert_open(&store, kind, &owner, "pending");
        assert!(claimed(&store, kind, &owner), "{kind}");
        assert_open(&store, kind, &owner, "pending");
        set_disposition(&store, kind, "successor");
        assert_open(&store, kind, &owner, "successor");

        set_disposition(&store, kind, "pending");
        apply(&store, &conversation, &task, kind);
        pass(&store);
        assert!(open_owners(&store).is_empty(), "{kind}");
        assert_eq!(disposition(&store, kind), settled, "{kind}");
    }
}

#[test]
fn a_committed_reply_marked_done_without_being_applied_is_still_claimed() {
    let (_dir, store, conversation, task) = fixture();
    let owner = ("proposal", task.plan_id.as_str());
    let turn = start_assignment(&store, &conversation, &task, owner, None);
    let reply = TurnResult::Report {
        text: "answer".into(),
        addressed: None,
        audit_response: None,
        blocker: false,
    };
    store.save_turn_result(&turn.id, &reply).unwrap();
    pass(&store);
    assert_eq!(open_owners(&store), [owner.1]);

    store.complete_committed_turn(&turn.id, false).unwrap();
    pass(&store);
    assert!(claimed(&store, owner.0, owner.1));
}

#[test]
fn an_older_assignment_table_gains_the_column_and_is_examined_once() {
    let (dir, store, conversation, task) = fixture();
    for owner in ["applied", "unapplied"] {
        complete_assignment(&store, &conversation, &task, "audit", owner);
    }
    record(&store, &conversation, "applied", "audit", &json!({}));
    store
        .db()
        .execute_batch(
            "DROP INDEX turn_assignments_open;
             ALTER TABLE turn_assignments DROP COLUMN closed;",
        )
        .unwrap();
    drop(store);

    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert!(query_plan(&store, OPEN_ASSIGNMENTS).contains("turn_assignments_open"));
    pass(&store);
    assert!(claimed(&store, "audit", "unapplied"));
    assert!(!claimed(&store, "audit", "applied"));
    assert_eq!(open_owners(&store), ["unapplied"]);
}
