use super::{git, ok};
use crate::lean::mail::lock_cancellable;
use crate::{Error, Result};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[cfg(test)]
mod cancel_tests;
#[cfg(test)]
pub(crate) mod observed;
#[cfg(test)]
mod tests;

static REPOSITORIES: Mutex<BTreeMap<PathBuf, &'static Mutex<()>>> = Mutex::new(BTreeMap::new());

thread_local! {
    /// What ends this thread's waits; only [`cancelled_by`] gives one that can be set.
    static CANCEL: RefCell<Arc<AtomicBool>> = RefCell::default();
}

struct Restore(Arc<AtomicBool>);

impl Drop for Restore {
    fn drop(&mut self) {
        CANCEL.set(self.0.clone());
    }
}

/// Runs `work` so that setting `cancel` ends its waits in [`wait_for`]. Only
/// waiting ends: a git command that already runs, and its hooks, go on.
pub(crate) fn cancelled_by<T>(cancel: &Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    let _restore = Restore(CANCEL.replace(cancel.clone()));
    work()
}

/// Takes `lock`; a free one is taken even when the work is cancelled.
pub(crate) fn wait_for(lock: &Mutex<()>) -> Result<MutexGuard<'_, ()>> {
    if let Ok(held) = lock.try_lock() {
        return Ok(held);
    }
    #[cfg(test)]
    let _waiting = observed::waiting(lock);
    CANCEL
        .with_borrow(|cancel| lock_cancellable(lock, cancel))
        .ok_or(Error::Cancelled)
}

/// For removing a temporary checkout once its work is done: a cancelled wait
/// leaves the checkout behind, and the work stays done.
pub(super) fn unless_cancelled(removal: Result<()>) -> Result<()> {
    match removal {
        Err(Error::Cancelled) => Ok(()),
        removal => removal,
    }
}

fn repository(dir: &Path) -> Result<&'static Mutex<()>> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let common = Path::new(&ok(dir, &args)?).canonicalize()?;
    Ok(*REPOSITORIES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(common)
        .or_insert_with(|| Box::leak(Box::default())))
}

pub(super) fn lock_for_one_command(dir: &Path) -> Result<MutexGuard<'static, ()>> {
    wait_for(repository(dir)?)
}

pub(crate) fn entries_git(dir: &Path, args: &[&str]) -> Result<Output> {
    let _held = lock_for_one_command(dir)?;
    git(dir, args)
}

pub(crate) fn entries_ok(dir: &Path, args: &[&str]) -> Result<String> {
    let _held = lock_for_one_command(dir)?;
    ok(dir, args)
}
