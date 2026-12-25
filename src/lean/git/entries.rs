use super::{git, ok};
use crate::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(test)]
pub(super) mod observed;
#[cfg(test)]
mod tests;

static REPOSITORIES: Mutex<BTreeMap<PathBuf, &'static Mutex<()>>> = Mutex::new(BTreeMap::new());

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
    Ok(repository(dir)?
        .lock()
        .unwrap_or_else(PoisonError::into_inner))
}

pub(crate) fn entries_git(dir: &Path, args: &[&str]) -> Result<Output> {
    let _held = lock_for_one_command(dir)?;
    git(dir, args)
}

pub(crate) fn entries_ok(dir: &Path, args: &[&str]) -> Result<String> {
    let _held = lock_for_one_command(dir)?;
    ok(dir, args)
}
