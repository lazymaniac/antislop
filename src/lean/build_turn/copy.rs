//! Copies the build output of the baseline into a checkout of a review, where it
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
use std::time::SystemTime;

/// What a copy is called until it is complete.
const UNFINISHED: &str = ".antislop-copy";

/// A checkout that a review made.
pub(super) struct ReviewCheckout {
    pub checkout: PathBuf,
    /// The state directory it belongs to.
    pub state: PathBuf,
}

impl ReviewCheckout {
    /// The one around `directory`; `None` for any other directory.
    pub fn around(directory: &Path) -> Option<Self> {
        let checkout = git::ok(directory, &["rev-parse", "--show-toplevel"]).ok()?;
        let checkout = PathBuf::from(checkout);
        let state = Pin::state_of(&checkout)?.to_path_buf();
        Some(Self { checkout, state })
    }

    pub fn review(&self) -> Option<&str> {
        self.checkout.parent()?.file_name()?.to_str()
    }
}

/// Gives `checkout` the build output that it lacks.
pub(super) fn give_output(checkout: &Path, state: &Path) -> Result<()> {
    let baseline = state.join(BASELINE);
    if !baseline.is_dir() {
        return Ok(());
    }
    // An agent may start two commands at once.
    let alone = File::open(checkout)?;
    alone.lock()?;
    let builds_anew = git::ignored(checkout)?.is_empty();
    let Some(_unchanged) = unchanged(&baseline, builds_anew)? else {
        return Ok(());
    };
    let mut copied = false;
    for entry in git::ignored(&baseline)? {
        copied |= copy_entry(&baseline, checkout, &entry)?;
    }
    if copied { renew(checkout) } else { Ok(()) }
}

/// Keeps the baseline from changing until the file is dropped. While a project
/// command runs there, this waits for its end if `wait` is set, and otherwise
/// returns `None`.
fn unchanged(baseline: &Path, wait: bool) -> Result<Option<File>> {
    let guard = baseline.parent().expect("the baseline has a directory");
    let guard = File::open(guard)?;
    let mut told = false;
    loop {
        match guard.try_lock_shared() {
            Ok(()) => return Ok(Some(guard)),
            Err(TryLockError::WouldBlock) if !wait => return Ok(None),
            Err(TryLockError::WouldBlock) => {
                if !told {
                    tell("waiting for the project's own commands, whose build output comes here");
                    told = true;
                }
                thread::sleep(WAIT);
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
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
