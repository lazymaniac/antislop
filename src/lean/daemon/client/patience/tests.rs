use super::super::launch::wait_for_daemon;
use super::super::tests::lock_state;
use super::super::*;
use super::Limits;
use crate::lean::daemon::lock_record::{self, StartPhase};
use std::fs::File;
use std::os::unix::net::UnixListener;
use std::process::{Child, Command};

const QUIET: Duration = Duration::from_millis(400);

type Wait = fn(&Path, Limits) -> Result<()>;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn shell(script: &str) -> Process {
    Process(Command::new("sh").args(["-c", script]).spawn().unwrap())
}

fn for_endpoint(state: &Path, limits: Limits) -> Result<()> {
    wait_for_endpoint(&Client::at(state), state, limits)
}

/// The spawned daemon stays alive and never answers.
fn for_daemon(state: &Path, limits: Limits) -> Result<()> {
    let mut child = shell("exec sleep 30");
    wait_for_daemon(&Client::at(state), &mut child.0, state, limits)
}

const WAITS: [Wait; 2] = [for_endpoint, for_daemon];

fn limits(phase: Duration) -> Limits {
    Limits {
        quiet: QUIET,
        phase_end: Instant::now() + phase,
    }
}

fn locked(phase: Option<StartPhase>) -> (tempfile::TempDir, File) {
    let directory = tempfile::tempdir().unwrap();
    let lock = lock_state(directory.path());
    lock_record::record_owner(&lock).unwrap();
    lock_record::record_phase(&lock, phase).unwrap();
    (directory, lock)
}

#[test]
fn a_phase_that_outlasts_the_connect_asks_the_user_to_wait() {
    let pid = std::process::id();
    for (phase, doing) in [
        (StartPhase::Starting, "starting"),
        (StartPhase::Migrating, "migrating stored checkouts"),
    ] {
        for wait in WAITS {
            let (directory, _lock) = locked(Some(phase));
            let started = Instant::now();
            let error = wait(directory.path(), limits(QUIET * 2)).unwrap_err();
            assert!(started.elapsed() >= QUIET * 2);
            assert_eq!(
                error.to_string(),
                format!(
                    "the daemon (pid {pid}) is still {doing}; no work is lost. Leave it running \
                     and try again shortly"
                )
            );
        }
    }
}

/// Records a phase for longer than the quiet limit, removes it and runs `then`.
/// Returns the wait's result and how long after the removal it came.
fn wait_through_a_phase(wait: Wait, then: fn(&Path)) -> (Result<()>, Duration) {
    let (directory, lock) = locked(Some(StartPhase::Migrating));
    let state = directory.path().to_owned();
    let daemon = std::thread::spawn(move || {
        std::thread::sleep(QUIET * 2);
        let removed = Instant::now();
        lock_record::record_phase(&lock, None).unwrap();
        then(&state);
        (lock, removed)
    });
    let result = wait(directory.path(), limits(QUIET * 10));
    let returned = Instant::now();
    let (_lock, removed) = daemon.join().unwrap();
    (result, returned.saturating_duration_since(removed))
}

fn answer_shortly(state: &Path) {
    std::thread::sleep(QUIET / 4);
    let listener = UnixListener::bind(crate::lean::daemon::socket(state)).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _: Option<Value> = crate::transport::read(&mut BufReader::new(&stream)).unwrap();
        crate::transport::write(&mut stream, &json!({"data": {}})).unwrap();
    });
}

#[test]
fn an_answer_shortly_after_a_long_phase_succeeds() {
    for wait in WAITS {
        wait_through_a_phase(wait, answer_shortly).0.unwrap();
    }
}

#[test]
fn silence_after_a_phase_is_reported_after_a_full_quiet_limit() {
    for (wait, message) in WAITS.into_iter().zip(["older build", "did not start"]) {
        let (result, after_removal) = wait_through_a_phase(wait, |_| {});
        let error = result.unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
        assert!(after_removal >= QUIET, "{after_removal:?}");
    }
}

#[test]
fn a_lock_holder_without_a_phase_keeps_the_stop_advice() {
    let (directory, _lock) = locked(None);
    let error = for_endpoint(directory.path(), limits(QUIET * 10))
        .unwrap_err()
        .to_string();
    let advice = format!("stop it with `kill {}`", std::process::id());
    assert!(error.contains("probably an older build"), "{error}");
    assert!(error.contains(&advice), "{error}");
}

#[test]
fn a_live_daemon_without_a_phase_did_not_start() {
    let (held, _lock) = locked(None);
    let crashed = tempfile::tempdir().unwrap();
    std::fs::write(crashed.path().join("core.lock"), "7\nmigrating\n").unwrap();
    for state in [held.path(), crashed.path()] {
        let error = for_daemon(state, limits(QUIET * 10)).unwrap_err();
        assert_eq!(error.to_string(), "the daemon did not start");
    }
}

#[test]
fn an_exited_daemon_is_reported_at_once_with_its_log_line() {
    let state = tempfile::tempdir().unwrap();
    std::fs::write(state.path().join("daemon.log"), "starting\nboom\n").unwrap();
    let mut child = shell("exit 3");
    let patient = Limits::new(Duration::from_secs(60));
    let started = Instant::now();
    let client = Client::at(state.path());
    let error = wait_for_daemon(&client, &mut child.0, state.path(), patient).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(
        error.to_string(),
        "the daemon exited (exit status: 3): boom"
    );
}
