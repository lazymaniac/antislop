use super::*;
use crate::lean::store::runtime_names::task_names::unnamed_tasks;

fn registry_with_conversation() -> (TempDir, Store, String) {
    let (dir, store) = registry();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    (dir, store, conversation)
}

/// A task row as an earlier version wrote it: without a registry row.
fn insert_task(store: &Store, conversation: &str, id: &str, spec: &str, created_ms: i64) {
    store
        .db()
        .execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) \
             VALUES(?1,?2,'plan',0,?3,'queued',?4)",
            params![id, conversation, spec, created_ms],
        )
        .unwrap();
}

fn selected(store: &Store) -> Vec<String> {
    let mut db = store.db();
    let tx = db.transaction().unwrap();
    let tasks = unnamed_tasks(&tx).unwrap();
    tasks.into_iter().map(|task| task.id).collect()
}

fn task_owner(store: &Store, id: &str) -> Option<Owner> {
    let identity = CheckoutIdentity::task("plan", id);
    owner_by_identity(&store.db(), Namespace::Checkout, &identity).unwrap()
}

fn compact_name(label: &str, id: &str, width: usize) -> String {
    let identity = CheckoutIdentity::task("plan", id);
    names::compact(label, &identity, |identity| hash(identity), width)
}

#[test]
fn backfill_selects_only_tasks_without_a_name() {
    let (dir, store, conversation) = registry_with_conversation();
    let specs = [writer_spec("t1", "first"), writer_spec("t2", "second")];
    store.add_plan(&conversation, &specs).unwrap();
    let registered = registry_rows(&store);
    let spec = writer_spec("t3", "legacy-fix").to_string();
    insert_task(&store, &conversation, "late-task", &spec, 1);
    let before = selected(&store);
    drop(store);

    let reopened = Store::open(&dir.path().join("core.db")).unwrap();
    let owner = task_owner(&reopened, "late-task").unwrap();
    assert_eq!(owner.name, format!("legacy-fix-{}", hash("plan:late-task")));
    let target = compact_name("legacy-fix", "late-task", names::WIDTHS[0]);
    assert_eq!(owner.target, Some(target));
    let rows = registry_rows(&reopened);
    assert_eq!(rows.len(), registered.len() + 1);
    assert!(registered.iter().all(|row| rows.contains(row)));
    assert_eq!(before, ["late-task"]);
    assert!(selected(&reopened).is_empty());
}

#[test]
fn backfill_names_in_order_of_creation_past_an_invalid_row() {
    let (dir, store, conversation) = registry_with_conversation();
    // The older task's unlabelled name is the younger task's first compact name.
    let contested = compact_name("", "younger-task", names::WIDTHS[0]);
    insert_task(&store, &conversation, "younger-task", "{}", 3);
    insert_task(&store, &conversation, &contested, "{}", 2);
    insert_task(&store, &conversation, "broken-task", "{not json", 1);
    assert_eq!(
        selected(&store),
        ["broken-task", &contested, "younger-task"]
    );
    drop(store);

    let reopened = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(task_owner(&reopened, &contested).unwrap().name, contested);
    let younger = task_owner(&reopened, "younger-task").unwrap();
    assert_eq!(younger.name, "younger-task");
    let wider = compact_name("", "younger-task", names::WIDTHS[1]);
    assert_eq!(younger.target, Some(wider));
    assert_eq!(task_owner(&reopened, "broken-task"), None);
    assert_eq!(selected(&reopened), ["broken-task"]);
}
