use super::repository;
use std::cell::RefCell;
use std::path::Path;
use std::sync::TryLockError;

thread_local! {
    static SEEN: RefCell<Option<Vec<(String, bool)>>> = RefCell::default();
}

pub(in crate::lean::git) fn command(dir: &Path, args: &[&str]) {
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
