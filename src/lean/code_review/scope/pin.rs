//! Keeps the commit of a review alive and checks it out, away from the
//! user's working tree.

use crate::lean::git;
use crate::lean::tasks::valid_checkout_name;
use crate::{Result, require};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const REFS: &str = "refs/antislop/code-review";
pub(super) const DIRECTORY: &str = "code-reviews";
/// Build output is only deleted when the disk has less room left than this: what
/// is deleted has to be built again.
const LEAST_ROOM: u64 = 20_000_000_000;
/// How often a checkout is put back whose index another git may hold, and the
/// time between two tries.
const TRIES: u32 = 20;
const BETWEEN_TRIES: Duration = Duration::from_millis(100);

/// The ref and checkouts of one review.
pub struct Pin<'a> {
    pub repository: &'a Path,
    /// The project's state directory.
    pub state: &'a Path,
    pub review: &'a str,
}

impl Pin<'_> {
    /// Holds `commit` against garbage collection until [`Pin::release`].
    pub fn keep(&self, commit: &str) -> Result<()> {
        let reference = self.reference()?;
        git::ok(self.repository, &["update-ref", &reference, commit]).map(drop)
    }

    /// The commit that [`Pin::keep`] holds.
    pub(in crate::lean) fn kept(&self) -> Result<String> {
        let commit = format!("{}^{{commit}}", self.reference()?);
        git::ok(self.repository, &["rev-parse", "--verify", &commit])
    }

    /// A detached worktree of `commit` called `name`. What an agent changed in
    /// it, in its files, its index or its `HEAD`, is put back; what git
    /// ignores, such as build output, stays until the disk is full. One that is
    /// missing or cannot be put back is made again.
    pub fn checkout(&self, name: &str, commit: &str) -> Result<PathBuf> {
        let path = self.directory()?.join(checked(name)?);
        if !restored(&path, commit) {
            self.add(&path, commit)?;
        }
        Ok(path)
    }

    /// Like [`Pin::checkout`], for one that others may be reading in: it is put
    /// back, but never made again under them.
    pub fn shared_checkout(&self, name: &str, commit: &str) -> Result<PathBuf> {
        let path = self.directory()?.join(checked(name)?);
        if !complete(&path) {
            self.add(&path, commit)?;
            return Ok(path);
        }
        let put_back = || {
            (0..TRIES).any(|_| {
                let done = restored(&path, commit);
                if !done {
                    thread::sleep(BETWEEN_TRIES);
                }
                done
            })
        };
        // No git that still runs keeps the index locked for so long.
        if !put_back() && remove_index_lock(&path)? {
            put_back();
        }
        // What differs now is being written at this moment, and the next turn
        // puts it back.
        Ok(path)
    }

    fn add(&self, path: &Path, commit: &str) -> Result<()> {
        if path.exists() {
            fs::remove_dir_all(path)?;
        }
        fs::create_dir_all(self.directory()?)?;
        git::add_detached(self.repository, path, commit)
    }

    /// Removes the checkouts and the ref; what is already gone stays gone.
    pub fn release(&self) -> Result<()> {
        self.discard_checkouts()?;
        let reference = self.reference()?;
        git::ok(self.repository, &["update-ref", "-d", &reference]).map(drop)
    }

    /// Removes the checkouts and keeps the commit held.
    pub fn discard_checkouts(&self) -> Result<()> {
        self.remove_checkout_directories()?;
        self.unregister("")
    }

    /// Removes every checkout but `kept`, which another still uses.
    pub(crate) fn discard_checkouts_except(&self, kept: &str) -> Result<()> {
        let directory = self.directory()?;
        if !directory.join(kept).exists() {
            return self.discard_checkouts();
        }
        for entry in fs::read_dir(directory)? {
            let name = entry?.file_name().into_string().ok();
            if let Some(name) = name.filter(|name| name != kept) {
                self.remove_named_checkout(&name)?;
            }
        }
        Ok(())
    }

    /// Removes the checkout `name` alone.
    pub fn remove_named_checkout(&self, name: &str) -> Result<()> {
        let name = checked(name)?;
        let path = self.directory()?.join(name);
        if path.exists() {
            fs::remove_dir_all(&path)?;
        }
        self.unregister(name)
    }

    /// Removes the checkout directories alone, when the repository that
    /// registered them is gone.
    pub fn remove_checkout_directories(&self) -> Result<()> {
        let directory = self.directory()?;
        if directory.exists() {
            fs::remove_dir_all(&directory)?;
        }
        Ok(())
    }

    /// Git lists a checkout until it is told, also when its directory is gone.
    /// `below` names one checkout; empty, it stands for all of them.
    fn unregister(&self, below: &str) -> Result<()> {
        let Ok(state) = self.state.canonicalize() else {
            return Ok(());
        };
        let directory = state.join(DIRECTORY).join(checked(self.review)?);
        let directory = directory.join(below);
        let list = ["worktree", "list", "--porcelain", "-z"];
        let listed = git::entries_ok(self.repository, &list)?;
        let checkouts = listed
            .split('\0')
            .filter_map(|field| field.strip_prefix("worktree "))
            .filter(|path| Path::new(path).starts_with(&directory));
        for checkout in checkouts {
            let remove = ["worktree", "remove", "--force", "--force", checkout];
            git::entries_ok(self.repository, &remove)?;
        }
        Ok(())
    }

    fn reference(&self) -> Result<String> {
        let review = checked(self.review)?;
        Ok(format!("{REFS}/{review}"))
    }

    /// The state directory that `checkout` belongs to, if a review made it.
    pub(in crate::lean) fn state_of(checkout: &Path) -> Option<&Path> {
        let reviews = checkout.parent()?.parent()?;
        let state = reviews.parent()?;
        (reviews.file_name()? == DIRECTORY).then_some(state)
    }

    /// Whether `commit` is checked out unchanged, besides what git ignores.
    pub(in crate::lean) fn holds(checkout: &Path, commit: &str) -> bool {
        let status = ["status", "--porcelain", "--untracked-files=all"];
        git::head(checkout).is_ok_and(|head| head == commit)
            // A branch that an agent switched to would be seen by the next one.
            && git::ok(checkout, &["branch", "--show-current"])
                .is_ok_and(|branch| branch.is_empty())
            && git::ok(checkout, &status).is_ok_and(|changed| changed.is_empty())
            // Marks that hide a changed file from `status` show as another letter.
            && git::ok(checkout, &["ls-files", "-v"])
                .is_ok_and(|files| files.lines().all(|file| file.starts_with("H ")))
    }

    pub(in crate::lean) fn directory(&self) -> Result<PathBuf> {
        Ok(self.state.join(DIRECTORY).join(checked(self.review)?))
    }

    /// The reviews that hold a ref in `repository`, whether or not they still
    /// exist.
    pub fn reviews_holding_refs(repository: &Path) -> Result<Vec<String>> {
        let listed = git::ok(repository, &["for-each-ref", "--format=%(refname)", REFS])?;
        let names = listed.lines().filter_map(|name| name.strip_prefix(REFS));
        let names = names.filter_map(|name| name.strip_prefix('/'));
        Ok(review_names(names.map(str::to_owned)))
    }

    /// The reviews that have a checkout directory below `state`, whether or
    /// not they still exist.
    pub fn reviews_on_disk(state: &Path) -> Result<Vec<String>> {
        let directory = state.join(DIRECTORY);
        if !directory.exists() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                names.extend(entry.file_name().into_string().ok());
            }
        }
        Ok(review_names(names.into_iter()))
    }
}

/// The names that a review can have; nothing else is ours to remove.
fn review_names(names: impl Iterator<Item = String>) -> Vec<String> {
    names.filter(|name| valid_checkout_name(name)).collect()
}

/// Removes the lock that a git command left which was ended, and says whether
/// there was one.
fn remove_index_lock(checkout: &Path) -> Result<bool> {
    let lock = git::ok(checkout, &["rev-parse", "--git-path", "index.lock"])?;
    match fs::remove_file(checkout.join(lock)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Git keeps a new worktree locked until its files are all written.
fn complete(checkout: &Path) -> bool {
    checkout.join(".git").is_file()
        && git::ok(checkout, &["rev-parse", "--git-path", "locked"])
            .is_ok_and(|lock| !checkout.join(lock).exists())
}

/// A checkout that cannot be put back to `commit` is one to make again.
fn restored(checkout: &Path, commit: &str) -> bool {
    complete(checkout)
        && git::reset_to_commit(checkout, commit).is_ok()
        && git::keep_room(checkout, LEAST_ROOM).is_ok()
        && Pin::holds(checkout, commit)
}

/// A name that is safe as one path component and inside a ref.
fn checked(name: &str) -> Result<&str> {
    require(
        valid_checkout_name(name),
        &format!("invalid review checkout name: {name}"),
    )?;
    Ok(name)
}
