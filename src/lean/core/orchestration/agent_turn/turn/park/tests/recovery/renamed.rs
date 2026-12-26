//! A parked turn whose state directory an upgrade renamed while it waited.

use super::*;
use crate::lean::paths::RENAMED_FROM;
use std::os::unix::ffi::OsStrExt;

impl Harness {
    /// `reopen`, with the state directory renamed in between as an upgrade
    /// renames it. Returns the former directory.
    pub(in super::super) fn reopen_renamed(&mut self, startup: Startup) -> PathBuf {
        let former = self.stop_daemon();
        let current = former.with_file_name("renamed");
        std::fs::rename(&former, &current).unwrap();
        std::fs::write(current.join(RENAMED_FROM), former.as_os_str().as_bytes()).unwrap();
        self.start_daemon(&current, startup);
        former
    }
}

/// Replaces the CLI double with one that runs the shipped Pi extension.
fn pi_double(harness: &Harness) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/pi_extension.mjs");
    let script = format!(
        "#!/bin/sh\nexec node '{}' --interactive --lifecycle \"$@\"\n",
        fixture.display()
    );
    std::fs::write(&harness.binary, script).unwrap();
}

/// A Pi session file with history, as Pi can resume it.
fn pi_session(path: &Path) {
    crate::lean::daemon::private_directory(path.parent().unwrap()).unwrap();
    let history = [
        json!({"type":"session","version":3,"id":"original"}),
        json!({"type":"message","id":"before"}),
    ];
    std::fs::write(path, format!("{}\n{}\n", history[0], history[1])).unwrap();
}

/// A parked Pi worker whose directory and session are below the state.
fn parked_below_state(harness: &Harness) -> (Parked, String) {
    let state = &harness.core.state;
    let cwd = state.join("scratch/parked");
    std::fs::create_dir_all(&cwd).unwrap();
    let session = state.join("pi/sessions/original.jsonl");
    pi_session(&session);
    let mut task = harness.task("held").remove(0);
    task.status = "working".into();
    harness.core.store.update_task(&task).unwrap();
    let record = Parked {
        provider: ProviderKind::Pi,
        session: Some(session.to_str().unwrap().into()),
        cwd: Some(cwd),
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 0,
        },
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    (record, turn)
}

/// Earlier versions stored the state directory with the launch settings.
fn name_state_in_park(harness: &Harness, turn: &str) {
    let changed = harness
        .core
        .store
        .db()
        .execute(
            "UPDATE parked_turns SET context=json_set(context,'$.spec.runtime',?2)
             WHERE turn_id=?1",
            params![turn, harness.core.state.to_str().unwrap()],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

fn assert_woken_in(harness: &Harness, turn: &str) {
    let state = &harness.core.state;
    let session = state.join("pi/sessions/original.jsonl");
    let context = harness
        .core
        .store
        .run_context(&harness.conversation, turn)
        .unwrap()
        .unwrap();
    assert_eq!(context.cwd, state.join("scratch/parked"));
    let finished = harness.core.store.turn_by_id(turn).unwrap().unwrap();
    assert_eq!(finished.session_id.as_deref(), session.to_str());
    assert!(std::fs::read_to_string(session).unwrap().contains(turn));
    let launches = std::fs::read_dir(state.join("pi"))
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().path().join("antislop.ts").is_file())
        .count();
    assert_eq!(launches, 1, "Pi was launched below the current state");
}

#[test]
fn parked_recovery_lifecycle_wakes_in_the_renamed_state_directory() {
    for stored_state in [false, true] {
        let mut harness = Harness::new(ProviderKind::Pi);
        pi_double(&harness);
        let (record, turn) = parked_below_state(&harness);
        if stored_state {
            name_state_in_park(&harness, &turn);
        }
        let former = harness.reopen_renamed(Startup::Hold);
        harness.advance_to(record.reset_at_ms.unwrap() + 200);
        assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
        assert!(!former.exists(), "{}", former.display());
        assert_woken_in(&harness, &turn);
    }
}

/// Parks an unlearned Codex turn below the state, renames the state and then
/// lets it search a temporary Codex home. `rollouts` fills that home, given the
/// former working directory and the turn.
fn wake_renamed_codex(rollouts: impl FnOnce(&Path, &Path, &str)) -> (Harness, String) {
    let mut harness = Harness::new(ProviderKind::Codex);
    let cwd = harness.core.state.join("scratch/parked");
    std::fs::create_dir_all(&cwd).unwrap();
    let turn = park_unlearned_codex(&harness, Some(cwd.clone()));
    // A stopped runtime restores no park, so none looks before the home is set.
    std::fs::write(harness.core.state.join("stopped"), []).unwrap();
    harness.reopen_renamed(Startup::Resume);
    let home = harness.directory.path().join("codex-home");
    rollouts(&home, &cwd, &turn);
    *harness.core.native.park.codex_home.lock().unwrap() = Some(home);
    std::fs::remove_file(harness.core.state.join("stopped")).unwrap();
    harness.core.restore_parks().unwrap();
    (harness, turn)
}

#[test]
fn parked_recovery_identity_finds_the_rollout_of_a_renamed_state_directory() {
    let (harness, turn) = wake_renamed_codex(|home, former, turn| {
        write_rollout(home, "former", former, turn);
    });
    until("the rollout identity is bound", || {
        harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref() == Some("former")
    });
    harness.assert_still_parked(&turn);
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
}

#[test]
fn parked_recovery_identity_binds_no_doubtful_rollout_after_a_rename() {
    type Rollouts = fn(&Path, &Path, &str);
    let cases: [Rollouts; 3] = [
        |home, former, turn| write_rollout(home, "unrelated", &former.join("other"), turn),
        |home, former, _| write_rollout(home, "other-turn", former, "another turn"),
        |home, former, turn| {
            write_rollout(home, "first", former, turn);
            write_rollout(home, "second", former, turn);
        },
    ];
    for rollouts in cases {
        let (harness, turn) = wake_renamed_codex(rollouts);
        // The lost session is reported only after a search found none.
        until("the search fails", || harness.loss_reported());
        assert_eq!(harness.turn(ORCHESTRATOR).unwrap().session_id, None);
        harness.assert_still_parked(&turn);
        harness.core.cancel(&harness.conversation);
        assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
    }
}
