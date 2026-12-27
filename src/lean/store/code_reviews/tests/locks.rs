//! A save writes and syncs its texts while other sessions go on. The tests use
//! only what the store had before the texts of a save shared one file.

use super::*;
use crate::lean::turn_result::TurnResult;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub(super) const MANY: usize = 3000;
/// Ends the wait of a save that holds a lock others need; nothing is timed.
const GIVE_UP: Duration = Duration::from_secs(60);

#[test]
fn other_sessions_go_on_while_a_finished_part_writes_its_texts() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let done = PartDone {
        findings: many_findings(),
        ..PartDone::default()
    };
    others_go_on(&fixture, || {
        fixture.store.finish_code_review_part(&review, 0, &done)
    });
}

#[test]
fn other_sessions_go_on_while_a_check_report_writes_its_texts() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let store = &fixture.store;
    let turn = store.start_turn(&fixture.conversation, "code-check:0", "codex", 0, None);
    let turn = turn.unwrap().id;
    let report = TurnResult::CheckReport {
        checks: Vec::new(),
        findings: many_findings(),
    };
    others_go_on(&fixture, || store.save_judged_result(&turn, &report));
    assert_eq!(fixture.every_id(&review).len(), MANY);
}

fn many_findings() -> Vec<NewFinding> {
    let long = |number| NewFinding {
        evidence: format!("evidence {number}"),
        ..finding(FindingState::Open)
    };
    (0..MANY).map(long).collect()
}

/// Holds `save` where its text is written and synced, and lets it go on once
/// a message and an event of another session are stored.
fn others_go_on(fixture: &Fixture, save: impl FnOnce() -> Result<()> + Send) {
    let store = &fixture.store;
    let other = store.create_conversation("/q").unwrap().id;
    let saved = held_at_sync(store, save, || {
        store.add_message(&other, "user", "still here").unwrap();
        let payload = json!({"note": "still here"});
        let appended = store.append_event(&other, None, None, "notice", &payload);
        appended.unwrap();
    });
    saved.unwrap();
}

/// Runs `meanwhile` while `save` waits in its first directory sync, then lets
/// the save go on and returns how it ended. A save that holds a lock which
/// `meanwhile` needs gives up waiting, and that fails the test.
pub(super) fn held_at_sync(
    store: &Store,
    save: impl FnOnce() -> Result<()> + Send,
    meanwhile: impl FnOnce(),
) -> Result<()> {
    let (held, done, gave_up) = hold_first_sync(store);
    let saved = thread::scope(|scope| {
        let saving = scope.spawn(save);
        held.recv_timeout(GIVE_UP).expect("the save writes a text");
        meanwhile();
        // The save may have given up waiting and ended already.
        let _ = done.send(());
        saving.join().unwrap()
    });
    assert!(
        !gave_up.load(Ordering::SeqCst),
        "the save went on before the work it was to wait for"
    );
    saved
}

/// Makes the first directory sync wait for word on the returned sender. The
/// flag says that it gave up waiting.
fn hold_first_sync(store: &Store) -> (Receiver<()>, Sender<()>, Arc<AtomicBool>) {
    let (holding, held) = channel();
    let (done, waiting) = channel::<()>();
    let gave_up = Arc::new(AtomicBool::new(false));
    let first = Mutex::new(Some((holding, waiting)));
    let flag = gave_up.clone();
    store.content.set_directory_sync_hook(move || {
        let channels = first.lock().unwrap().take();
        if let Some((holding, waiting)) = channels {
            holding.send(()).unwrap();
            flag.store(waiting.recv_timeout(GIVE_UP).is_err(), Ordering::SeqCst);
        }
        Ok(())
    });
    (held, done, gave_up)
}
