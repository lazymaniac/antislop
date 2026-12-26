use super::*;
use crate::config::Config;
use crate::lean::{Core, Startup};
use crate::test_resources::{TestDir, tempdir};
use std::sync::Arc;

fn fixture() -> (TestDir, Store, String) {
    let dir = tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap().id;
    (dir, store, conversation)
}

/// Whether the conversation is paused, and whether by the user.
fn pause_state(store: &Store, conversation: &str) -> (bool, bool) {
    (
        store.paused(conversation).unwrap(),
        store.paused_by_user(conversation).unwrap(),
    )
}

/// The `pauses` and `restart_holds` row counts.
fn rows(store: &Store) -> (i64, i64) {
    store
        .db()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM pauses),(SELECT COUNT(*) FROM restart_holds)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn paused_events(store: &Store, conversation: &str) -> Vec<bool> {
    store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "paused")
        .map(|event| event.payload["paused"].as_bool().unwrap())
        .collect()
}

#[test]
fn a_restart_hold_is_a_pause_the_user_did_not_make() {
    let (_dir, store, conversation) = fixture();
    assert!(store.hold_for_restart(&conversation).unwrap());
    assert_eq!(pause_state(&store, &conversation), (true, false));
    assert!(!store.hold_for_restart(&conversation).unwrap());
    assert_eq!(rows(&store), (1, 1));
    assert_eq!(paused_events(&store, &conversation), [true]);
}

#[test]
fn a_user_pause_takes_over_a_restart_hold() {
    let (_dir, store, conversation) = fixture();
    store.hold_for_restart(&conversation).unwrap();
    store.set_paused(&conversation, true).unwrap();
    assert_eq!(pause_state(&store, &conversation), (true, true));
    assert_eq!(rows(&store), (1, 0));
    assert_eq!(paused_events(&store, &conversation), [true, true]);
    store.set_paused(&conversation, true).unwrap();
    assert_eq!(paused_events(&store, &conversation), [true, true]);
}

#[test]
fn continuing_a_restart_hold_clears_the_pause_and_its_marker() {
    let (_dir, store, conversation) = fixture();
    store.hold_for_restart(&conversation).unwrap();
    store.set_paused(&conversation, false).unwrap();
    assert_eq!(pause_state(&store, &conversation), (false, false));
    assert_eq!(rows(&store), (0, 0));
    assert_eq!(paused_events(&store, &conversation), [true, false]);
}

#[test]
fn a_restart_hold_leaves_a_user_pause_unchanged() {
    let (_dir, store, conversation) = fixture();
    store.set_paused(&conversation, true).unwrap();
    assert!(!store.hold_for_restart(&conversation).unwrap());
    assert_eq!(pause_state(&store, &conversation), (true, true));
    assert_eq!(rows(&store), (1, 0));
    assert_eq!(paused_events(&store, &conversation), [true]);
}

#[test]
fn a_database_without_the_restart_hold_table_reads_its_pause_as_the_users() {
    let (dir, store, conversation) = fixture();
    store.set_paused(&conversation, true).unwrap();
    store
        .db()
        .execute_batch("DROP TABLE restart_holds")
        .unwrap();
    drop(store);

    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(pause_state(&store, &conversation), (true, true));
    assert_eq!(rows(&store), (1, 0));
}

#[test]
fn a_restart_hold_marker_survives_reopening_the_store() {
    let (dir, store, conversation) = fixture();
    store.hold_for_restart(&conversation).unwrap();
    drop(store);

    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(pause_state(&store, &conversation), (true, false));
}

#[test]
fn an_older_binary_continuing_a_restart_hold_removes_its_marker() {
    let (_dir, store, conversation) = fixture();
    store.hold_for_restart(&conversation).unwrap();
    store.db().execute("DELETE FROM pauses", []).unwrap();
    assert_eq!(rows(&store), (0, 0));
    store
        .db()
        .execute(
            "INSERT INTO pauses(conversation_id) VALUES(?1)",
            [&conversation],
        )
        .unwrap();
    assert_eq!(pause_state(&store, &conversation), (true, true));
}

#[test]
fn deleting_a_session_removes_its_restart_hold() {
    let (_dir, store, conversation) = fixture();
    store.hold_for_restart(&conversation).unwrap();
    store.delete_session(&conversation).unwrap();
    assert_eq!(rows(&store), (0, 0));
}

fn open_core(state: &Path, startup: Startup) -> Arc<Core> {
    let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
    Core::open_with(state, config, startup).unwrap()
}

/// A conversation whose orchestrator turn the next start finds cut off.
fn cut_off_conversation(core: &Core, project: &str) -> String {
    let conversation = core.store.create_conversation(project).unwrap().id;
    let message = core
        .store
        .add_message(&conversation, "user", "what next?")
        .unwrap();
    core.store
        .start_turn(&conversation, "orchestrator", "codex", message.seq, None)
        .unwrap();
    conversation
}

fn notices(store: &Store, conversation: &str) -> usize {
    store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .iter()
        .filter(|event| event.kind == "notice")
        .filter_map(|event| event.payload["text"].as_str())
        .filter(|text| text.contains("paused so you can change the configuration"))
        .count()
}

#[test]
fn a_held_start_marks_only_the_restart_hold_it_sets() {
    let dir = tempdir();
    let state = dir.path().join("state");
    let project = dir.path().to_str().unwrap();
    let core = open_core(&state, Startup::Resume);
    let held = cut_off_conversation(&core, project);
    let paused = cut_off_conversation(&core, project);
    core.store.set_paused(&paused, true).unwrap();
    drop(core);

    for _ in 0..2 {
        let core = open_core(&state, Startup::Hold);
        assert_eq!(pause_state(&core.store, &held), (true, false));
        assert_eq!(pause_state(&core.store, &paused), (true, true));
        assert_eq!(notices(&core.store, &held), 1);
        assert_eq!(notices(&core.store, &paused), 0);
    }
}
