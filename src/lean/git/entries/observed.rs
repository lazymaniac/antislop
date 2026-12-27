use super::{lock_for_one_command, repository};
use std::cell::RefCell;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

static WAITING: Mutex<Vec<usize>> = Mutex::new(Vec::new());

pub(super) struct Waiting(usize);

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut waiting = WAITING.lock().unwrap();
        let own = waiting.iter().position(|lock| *lock == self.0).unwrap();
        waiting.swap_remove(own);
    }
}

pub(super) fn waiting(lock: &Mutex<()>) -> Waiting {
    let lock = ptr::from_ref(lock).addr();
    WAITING.lock().unwrap().push(lock);
    Waiting(lock)
}

/// Holds the lock of `dir`'s repository, as a running git command does.
pub(crate) fn hold_worktrees(dir: &Path) -> MutexGuard<'static, ()> {
    lock_for_one_command(dir).unwrap()
}

/// How many threads wait for the lock of `dir`'s repository.
pub(crate) fn worktree_waiters(dir: &Path) -> usize {
    let lock = ptr::from_ref(repository(dir).unwrap()).addr();
    let waiting = WAITING.lock().unwrap();
    waiting.iter().filter(|held| **held == lock).count()
}

thread_local! {
    static SEEN: RefCell<Option<Vec<(String, bool)>>> = RefCell::default();
}

pub(in crate::lean::git) fn command(dir: &Path, args: &[&str]) {
    // Skips options before the command, such as `-c core.hooksPath=…`.
    let options = args.chunks(2).take_while(|pair| pair[0] == "-c").count();
    let args = &args[2 * options..];
    let entries = matches!(args, ["worktree", ..] | ["branch", "-D" | "-m", ..]);
    if !entries || SEEN.with(|seen| seen.borrow().is_none()) {
        return;
    }
    let lock = repository(dir).unwrap();
    let held = matches!(lock.try_lock(), Err(TryLockError::WouldBlock));
    SEEN.with(|seen| {
        let name = args[..2].join(" ");
        seen.borrow_mut().as_mut().unwrap().push((name, held));
    });
}

pub(super) fn record(run: impl FnOnce()) -> Vec<(String, bool)> {
    SEEN.with(|seen| *seen.borrow_mut() = Some(Vec::new()));
    run();
    SEEN.with(|seen| seen.borrow_mut().take().unwrap())
}

/// Waits for a state; the deadline only ends a test that would hang.
pub(crate) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Lets the waiting scripts of its directory go on, at the latest on drop.
pub(crate) struct Release(PathBuf);

impl Release {
    pub(crate) fn now(&self) {
        fs::write(self.0.join("release"), "").unwrap();
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        self.now();
    }
}

/// A script that records each run in `signals/entered` and then waits until
/// `signals/release` exists.
pub(crate) fn waiting_script(path: &Path, signals: &Path) -> Release {
    let dir = signals.display();
    let script = format!(
        "#!/bin/sh\necho run >> '{dir}/entered'\nwhile [ ! -f '{dir}/release' ]; do sleep 0.01; done\n"
    );
    fs::write(path, script).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
    Release(signals.to_path_buf())
}

/// [`waiting_script`] as the hook `name` of the repository at `project`.
pub(crate) fn waiting_hook(project: &Path, name: &str, signals: &Path) -> Release {
    let hooks = project.join(".git/hooks");
    let path = hooks.to_string_lossy();
    super::ok(project, &["config", "core.hooksPath", &path]).unwrap();
    fs::create_dir_all(&hooks).unwrap();
    waiting_script(&hooks.join(name), signals)
}

/// How often the waiting scripts of `signals` have started.
pub(crate) fn entered(signals: &Path) -> usize {
    fs::read_to_string(signals.join("entered")).map_or(0, |runs| runs.lines().count())
}
