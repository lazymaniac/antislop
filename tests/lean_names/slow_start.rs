//! The first start after a state rename, with a checkout repair that lasts as
//! long as the test wants it to.
use super::*;

/// Makes `git status` in the project wait until the returned guard is dropped.
/// `git worktree repair` does not run the script.
fn hold_repairs(fixture: &Renaming) -> common::ReleaseOnDrop {
    let root = fixture.project.parent().unwrap();
    let release = root.join("release-repair");
    let reached = repair_reached(fixture);
    let script = root.join("held-status");
    let wait = format!(
        "#!/bin/sh\n: > '{}'\nwhile [ -e \"$0\" ] && [ ! -e '{}' ]; do sleep 0.02; done\nexit 1\n",
        reached.display(),
        release.display()
    );
    fs::write(&script, wait).unwrap();
    fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    let script = script.to_str().unwrap();
    git(&fixture.project, &["config", "core.fsmonitor", script]);
    common::ReleaseOnDrop(release)
}

/// Exists once a held `git status` is running.
fn repair_reached(fixture: &Renaming) -> PathBuf {
    fixture.project.parent().unwrap().join("repair-reached")
}

/// A renamed legacy state with dirty checkouts, and their work before it.
fn renamed_dirty_state(fixture: &Renaming) -> (PathBuf, Vec<String>) {
    let legacy = fixture.legacy_state();
    let (core, _, _) = blocked_writers(&legacy, &fixture.project, fixture.config.clone());
    drop(core);
    released(&legacy);
    for entry in fs::read_dir(legacy.join("worktrees")).unwrap() {
        dirty(&entry.unwrap().path());
    }
    let work = repository_work(&fixture.project, &legacy);
    let state = paths::open_project_state(&fixture.project).unwrap().path;
    (state, work)
}

fn migrating(state: &Path) -> bool {
    fs::read_to_string(state.join("core.lock")).is_ok_and(|text| text.ends_with("\nmigrating\n"))
}

fn assert_repaired(fixture: &Renaming, state: &Path, work: &[String]) {
    let pending = query(state, "SELECT current FROM runtime_moves WHERE done=0");
    assert_eq!(pending, Vec::<String>::new());
    let former = fixture
        .projects
        .join(paths::project_identity(&fixture.project).unwrap());
    let listed = git(&fixture.project, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains(former.to_str().unwrap()), "{listed}");
    assert_eq!(repository_work(&fixture.project, state), work);
}

#[test]
fn connects_wait_for_a_repair_that_outlasts_their_usual_limits() {
    let _exclusive = exclusive();
    let fixture = Renaming::new("project");
    let (state, work) = renamed_dirty_state(&fixture);

    let pids = thread::scope(|scope| {
        let held = hold_repairs(&fixture);
        let first = scope.spawn(|| fixture.connect(&state));
        common::wait_until("the daemon never migrated", || migrating(&state));
        let second = scope.spawn(|| fixture.connect(&state));
        let reached = repair_reached(&fixture);
        common::wait_until("no repair was held", || reached.exists());
        thread::sleep(Duration::from_secs(11));
        assert!(migrating(&state));
        assert!(!first.is_finished() && !second.is_finished());
        drop(held);
        [first, second].map(|connect| daemon_pid(&connect.join().unwrap()))
    });

    assert_eq!(pids[0], pids[1]);
    let lock = fs::read_to_string(state.join("core.lock")).unwrap();
    assert_eq!(lock, format!("{}\n", pids[0]));
    assert_repaired(&fixture, &state, &work);
}

#[test]
fn a_start_finishes_the_repair_of_a_daemon_killed_while_migrating() {
    let _exclusive = exclusive();
    let fixture = Renaming::new("project");
    let (state, work) = renamed_dirty_state(&fixture);

    thread::scope(|scope| {
        let _held = hold_repairs(&fixture);
        let connect = scope.spawn(|| {
            let binary = Path::new(env!("CARGO_BIN_EXE_antislop"));
            Client::connect(&fixture.project, &fixture.config_path, &state, binary)
        });
        let reached = repair_reached(&fixture);
        common::wait_until("no repair was held", || reached.exists());
        assert!(migrating(&state));
        let daemon = antislop::lean::daemon::state_lock_owner(&state).unwrap() as libc::pid_t;
        // SAFETY: the daemon this test started leads its own process group,
        // which also holds the Git that waits for the script.
        assert_eq!(unsafe { libc::kill(-daemon, libc::SIGKILL) }, 0);
        let error = connect.join().unwrap().err().unwrap().to_string();
        assert!(error.contains("the daemon exited"), "{error}");
    });
    released(&state);
    assert!(migrating(&state), "the crashed daemon left its phase");
    let pending = query(&state, "SELECT current FROM runtime_moves WHERE done=0");
    assert!(!pending.is_empty());

    daemon_pid(&fixture.connect(&state));
    assert_repaired(&fixture, &state, &work);
}
