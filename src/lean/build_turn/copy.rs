//! Copies the build output of the baseline into the checkout of an agent, where it
//! spares a build of all the libraries.
//!
//! The copies share their disk blocks with the original until one of them
//! changes, so they take seconds and hardly any space. On a file system that
//! cannot do that, nothing is copied and the agent builds everything itself.

use super::{WAIT, tell};
use crate::lean::code_review::Pin;
use crate::lean::core::migration::relocation::BASELINE;
use crate::lean::git;
use crate::lean::paths::present;
use crate::{Result, invalid};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// What a copy is called until it is complete.
const UNFINISHED: &str = ".antislop-copy";

/// How long the agent of a task waits for the project's own commands. They run
/// for every task, and a slow one takes longer than a build from nothing.
const TASK_PATIENCE: Duration = Duration::from_secs(3 * 60);

/// A checkout that antislop made for an agent: of a review, or of a task.
pub(super) struct AgentCheckout {
    pub checkout: PathBuf,
    /// The state directory it belongs to.
    pub state: PathBuf,
}

impl AgentCheckout {
    /// The one around `directory`; `None` for any other directory.
    pub fn around(directory: &Path) -> Option<Self> {
        let checkout = git::ok(directory, &["rev-parse", "--show-toplevel"]).ok()?;
        let checkout = PathBuf::from(checkout);
        let state = Pin::state_of(&checkout).or_else(|| state_of_task(&checkout))?;
        let state = state.to_path_buf();
        Some(Self { checkout, state })
    }

    /// `None` when it is of a task.
    pub fn review(&self) -> Option<&str> {
        Pin::state_of(&self.checkout)?;
        self.checkout.parent()?.file_name()?.to_str()
    }

    /// Gives `checkout`, in which a command of this agent runs, the build output
    /// that it lacks. In a review the project's own commands run only once, so
    /// its agents wait for their end.
    pub fn supply(&self, checkout: &Path) -> Result<()> {
        let patience = self.review().map_or(TASK_PATIENCE, |_| Duration::MAX);
        give_output(checkout, &self.state, patience)
    }
}

/// The state directory that `checkout` belongs to, if it is of a task.
fn state_of_task(checkout: &Path) -> Option<&Path> {
    let tasks = checkout.parent()?;
    let state = tasks.parent()?;
    (tasks.file_name()? == "worktrees" && state.join(BASELINE).is_dir()).then_some(state)
}

/// Copies what `checkout` lacks, unless the project's own commands keep the
/// baseline for longer than `patience`.
pub(super) fn give_output(checkout: &Path, state: &Path, patience: Duration) -> Result<()> {
    let baseline = state.join(BASELINE);
    if !baseline.is_dir() {
        return Ok(());
    }
    // An agent may start two commands at once.
    let alone = File::open(checkout)?;
    alone.lock()?;
    let builds_anew = git::ignored(checkout)?.is_empty();
    let patience = if builds_anew {
        patience
    } else {
        Duration::ZERO
    };
    let Some(_unchanged) = unchanged(&baseline, patience)? else {
        return Ok(());
    };
    let mut copied = false;
    for entry in git::ignored(&baseline)? {
        copied |= copy_entry(&baseline, checkout, &entry)?;
    }
    if copied { renew(checkout) } else { Ok(()) }
}

/// Keeps the baseline from changing until the file is dropped. While a project
/// command runs there, this waits for its end; `None` if that takes longer than
/// `patience`.
fn unchanged(baseline: &Path, patience: Duration) -> Result<Option<File>> {
    let guard = baseline.parent().expect("the baseline has a directory");
    let guard = File::open(guard)?;
    // Held while this waits, it keeps the next command from starting first.
    let first = File::open(baseline)?;
    let started = Instant::now();
    let mut told = false;
    while !(shares(&first)? && shares(&guard)?) {
        if started.elapsed() >= patience {
            return Ok(None);
        }
        if !told {
            tell("waiting for the project's own commands, whose build output comes here");
            told = true;
        }
        thread::sleep(WAIT);
    }
    Ok(Some(guard))
}

/// Takes the lock together with others that only read, unless it is held alone.
fn shares(lock: &File) -> Result<bool> {
    match lock.try_lock_shared() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Copies one file or directory, unless the checkout has it already.
fn copy_entry(baseline: &Path, checkout: &Path, entry: &Path) -> Result<bool> {
    let target = checkout.join(entry);
    let has_place = target.parent().is_some_and(Path::is_dir);
    if present(&target)? || !has_place {
        return Ok(false);
    }
    let unfinished = checkout.join(UNFINISHED);
    remove(&unfinished)?;
    let source = baseline.join(entry);
    let made = clone(&source, &unfinished).and_then(|()| fs::rename(&unfinished, &target));
    if let Err(error) = made {
        remove(&unfinished)?;
        return Err(invalid(format!("{}: {error}", source.display())));
    }
    Ok(true)
}

fn remove(path: &Path) -> io::Result<()> {
    let removed = match path.symlink_metadata() {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Copies `from` with the times of its files, by which build tools tell what is
/// up to date. Sockets and the like are left out.
fn clone(from: &Path, to: &Path) -> io::Result<()> {
    let found = from.symlink_metadata()?;
    let kind = found.file_type();
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if kind.is_file() {
        return clone_file(from, to);
    }
    if kind.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            clone(&entry.path(), &to.join(entry.file_name()))?;
        }
        fs::set_permissions(to, found.permissions())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let name = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    // SAFETY: both names end with a zero byte and outlive the call.
    match unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (source, copy) = (File::open(from)?, File::create_new(to)?);
    // SAFETY: this frame owns both descriptors.
    if unsafe { libc::ioctl(copy.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let found = source.metadata()?;
    copy.set_modified(found.modified()?)?;
    copy.set_permissions(found.permissions())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn clone_file(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Makes every file of the project newer than the copied output. A build tool
/// then keeps the libraries it built and builds the project itself again, with
/// what the agent has changed and with the paths of this checkout.
fn renew(checkout: &Path) -> Result<()> {
    let now = SystemTime::now();
    for path in git::not_ignored(checkout)? {
        let path = checkout.join(path);
        // A deleted file is still listed, and a link has no time of its own.
        if path.symlink_metadata().is_ok_and(|found| found.is_file()) {
            File::open(&path)?.set_modified(now)?;
        }
    }
    git::note_times(checkout)
}
