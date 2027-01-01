//! Checkouts in which the reviewed commit is built already.
//!
//! An agent that has changed nothing has nothing to build. Its command runs in
//! one of these instead of in its own checkout, so the first such command builds
//! the commit there and all later ones, of every agent, find it done. A build
//! tool that writes paths into its output finds them right, as the output is
//! never moved. One command at a time works in each, and another is made only when
//! the wait for the first gets too long.

use super::copy::ReviewCheckout;
use super::{WAIT, tell};
use crate::Result;
use crate::lean::code_review::Pin;
use crate::lean::paths::try_lock;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// A checkout that no other command uses until this is dropped.
pub(super) struct Built {
    pub checkout: PathBuf,
    _alone: File,
}

impl Built {
    /// The directory in it that stands for `directory` in the agent's checkout.
    pub fn directory(&self, own: &ReviewCheckout, directory: &Path) -> PathBuf {
        let inside = directory
            .strip_prefix(&own.checkout)
            .unwrap_or(Path::new(""));
        self.checkout.join(inside)
    }
}

/// How many of these checkouts a review may have, and how long a command waits for
/// one before another is made.
#[derive(Clone, Copy)]
pub(super) struct Supply {
    pub most: usize,
    pub patience: Duration,
}

/// `None` when the agent has changed something, when a command names the files
/// of its checkout, or when all that there may be stay taken.
pub(super) fn take(
    own: &ReviewCheckout,
    command: &[String],
    supply: Supply,
) -> Result<Option<Built>> {
    let checkout = own.checkout.to_string_lossy();
    if command.iter().any(|word| word.contains(&*checkout)) {
        return Ok(None);
    }
    let Some(review) = own.review() else {
        return Ok(None);
    };
    let pin = Pin {
        repository: &own.checkout,
        state: &own.state,
        review,
    };
    let commit = pin.kept()?;
    match Pin::holds(&own.checkout, &commit) {
        true => wait(&pin, &commit, supply),
        false => Ok(None),
    }
}

/// Once the commit is built, a command takes seconds, and in another checkout it
/// would have to be built first. So it pays to wait for one that is taken.
fn wait(pin: &Pin<'_>, commit: &str, supply: Supply) -> Result<Option<Built>> {
    let started = Instant::now();
    let mut told = false;
    loop {
        let waited = started.elapsed() >= supply.patience;
        let may_make = |made| made == 0 || waited && made < supply.most;
        let found = free(pin, commit, may_make)?;
        if found.is_some() || waited {
            return Ok(found);
        }
        if !told {
            tell("waiting for the command of another agent, which runs where this commit is built");
            told = true;
        }
        thread::sleep(WAIT);
    }
}

/// The first one that nobody uses, put back to `commit`. A missing one is made if
/// `may_make` says so to the number of those that there are.
fn free(pin: &Pin<'_>, commit: &str, may_make: impl Fn(usize) -> bool) -> Result<Option<Built>> {
    let directory = pin.directory()?;
    // Two commands that start at once must not choose the same one.
    let choosing = File::open(&directory)?;
    choosing.lock()?;
    let name = |made: usize| format!("built-{}", made + 1);
    let is_taken = |made: &usize| is_taken(&directory.join(name(*made)));
    let made = (0..).find(|made| !is_taken(made)).unwrap_or_default();
    let name = name(made);
    if !directory.join(&name).exists() && !may_make(made) {
        return Ok(None);
    }
    let checkout = pin.checkout(&name, commit)?;
    let alone = File::open(mark(&checkout))?;
    alone.lock()?;
    Ok(Some(Built {
        checkout,
        _alone: alone,
    }))
}

/// The file whose lock says that a command works in `checkout`.
fn mark(checkout: &Path) -> PathBuf {
    checkout.join(".git")
}

fn is_taken(checkout: &Path) -> bool {
    File::open(mark(checkout)).is_ok_and(|mark| !try_lock(&mark))
}
