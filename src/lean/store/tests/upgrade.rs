use super::*;
use crate::test_resources::{TestDir, tempdir};
use std::slice;

/// Leaves a database the way the release without recovery claims wrote it.
const WITHOUT_RECOVERY_SCHEMA: &str = "DROP TABLE turn_assignments;
    DROP TABLE interruption_claims;
    DROP TABLE workflow_cancellations;
    ALTER TABLE turns DROP COLUMN recovery_origin;";

struct OlderDatabase {
    dir: TestDir,
    conversation: String,
    orchestrator: String,
    /// Running turns with the claim kind and owner each must be given.
    owned: [(String, &'static str, String); 4],
}

fn running(store: &Store, conversation: &str, role: &str, plan: Option<&str>) -> String {
    store
        .start_turn(conversation, role, "codex", 0, plan)
        .unwrap()
        .id
}

fn older_database() -> OlderDatabase {
    let dir = tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap().id;
    let task = planned_task(&store, &conversation);
    let orchestrator = running(&store, &conversation, "orchestrator", None);
    let owned = [
        ("plan-reviewer".to_owned(), "proposal", &task.plan_id),
        ("auditor".to_owned(), "audit", &task.plan_id),
        (format!("code-review:{}", task.id), "code_review", &task.id),
        (format!("worker:{}", task.id), "task", &task.id),
    ]
    .map(|(role, kind, owner)| {
        let turn = running(&store, &conversation, &role, Some(&task.plan_id));
        (turn, kind, owner.clone())
    });
    store.db().execute_batch(WITHOUT_RECOVERY_SCHEMA).unwrap();
    OlderDatabase {
        dir,
        conversation,
        orchestrator,
        owned,
    }
}

fn assert_claimed(store: &Store, older: &OlderDatabase) {
    for (turn, kind, owner) in &older.owned {
        let claim = store.pending_workflow_interruption(kind, owner).unwrap();
        assert_eq!(claim.unwrap().origin_turn_id.as_ref(), Some(turn), "{kind}");
    }
    let turns = older.owned.iter().map(|(turn, ..)| turn);
    for turn in turns.chain([&older.orchestrator]) {
        let claim = store.interruption_claim_for_turn(turn).unwrap().unwrap();
        assert_eq!(claim.disposition, "pending");
    }
}

#[test]
fn turns_left_running_in_an_older_database_are_claimed_after_the_upgrade() {
    let older = older_database();
    let path = older.dir.path().join("core.db");
    let claims = |store: &Store| {
        let pending = store.pending_interruption_claims(&older.conversation);
        pending.unwrap().len()
    };

    let store = Store::open(&path).unwrap();
    let cut_off = store.interrupt_running_turns().unwrap();
    assert_eq!(cut_off, slice::from_ref(&older.conversation));
    assert_claimed(&store, &older);
    assert_eq!(claims(&store), 2 * older.owned.len() + 1);
    drop(store);

    let store = Store::open(&path).unwrap();
    assert!(store.interrupt_running_turns().unwrap().is_empty());
    assert_eq!(claims(&store), 2 * older.owned.len() + 1);
}

#[test]
fn an_existing_database_gains_claims_without_reviving_history() {
    let dir = tempdir();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("/p").unwrap().id;
    for status in [TurnStatus::Done, TurnStatus::Cancelled] {
        let turn = running(&store, &conversation, "orchestrator", None);
        store.finish_turn(&turn, status, None).unwrap();
    }
    store.db().execute_batch(WITHOUT_RECOVERY_SCHEMA).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert!(store.interrupt_running_turns().unwrap().is_empty());
    assert!(store.pending_interruption_claims_all().unwrap().is_empty());
    let last = store.last_turn(&conversation, "orchestrator").unwrap();
    assert_eq!(last.unwrap().status, TurnStatus::Cancelled);
}
