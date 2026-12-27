use crate::hash;
use crate::lean::core::plan::helpers::{is_legacy_base_name, legacy_base_name};
use crate::lean::core::worktree::legacy::{adopt_checkouts, branch_checkout_names};
use crate::lean::core::worktree::paths::{
    checkout_directories, task_path_component, worktree_directory,
};
use crate::lean::paths::{present, project_identity};
use crate::lean::store::runtime_moves::{PendingName, RuntimeMove};
use crate::lean::store::runtime_names::{
    self, CheckoutIdentity, NameRequest, Namespace, session_branch_identity,
};
use crate::lean::*;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

mod adopt;
mod checkout;
mod queue;
mod records;
pub(in crate::lean) mod relocation;
mod rename;
mod reports;
mod repository;
mod sessions;
#[cfg(test)]
mod tests;
use checkout::{occupied, refuse_symlink};
use queue::Resource;
use rename::taken_back;
pub(in crate::lean) use reports::Report;
pub(super) use reports::announce;
use reports::{Refusals, refused, unadopted};
use repository::{Repository, checked_out_branch, require_repository};

const BELOW_CLIENT_START_LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug)]
pub(in crate::lean) struct Budget {
    /// No further resource is started once this has passed.
    pub limit: Duration,
    /// Tests stop the run after this many completed steps, as a crash would.
    pub stop_after: Option<usize>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            limit: BELOW_CLIENT_START_LIMIT,
            stop_after: None,
        }
    }
}

pub(in crate::lean) fn run(store: &Store, state: &Path, budget: Budget) -> Result<Vec<Report>> {
    let started = Instant::now();
    let state = state.canonicalize()?;
    let mut migration = Migration {
        store,
        state: &state,
        repositories: BTreeMap::new(),
        own_repositories: OnceCell::new(),
        steps_left: budget.stop_after,
    };
    let mut reports = Vec::new();
    match migration.relocate(&mut reports) {
        Ok(()) => {}
        Err(Failure::Interrupted) => return Err(interrupted()),
        Err(Failure::Refused(error)) => {
            store.block_prune();
            reports.push(migration.relocation_failure(&error));
            return Ok(reports);
        }
    }
    reports.extend(migration.adopt().into_iter().map(unadopted));
    let mut refusals = Refusals::new();
    let deadline = started + budget.limit;
    reports.extend(migration.attempt_all(deadline, &mut refusals)?);
    migration.settle_sessions(&mut reports)?;
    reports.extend(refusals.into_iter().map(refused));
    Ok(reports)
}

fn interrupted() -> Error {
    Error::Invalid("migration interrupted".into())
}

fn noted<T: Default>(failures: &mut BTreeSet<String>, result: Result<T>) -> T {
    result.unwrap_or_else(|error| {
        failures.insert(error.to_string());
        T::default()
    })
}

enum Failure {
    Refused(Error),
    Interrupted,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Refused(error)
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Refused(error.into())
    }
}

struct Migration<'a> {
    store: &'a Store,
    state: &'a Path,
    repositories: BTreeMap<String, Rc<Repository>>,
    /// Identities, read once a checkout asks for them.
    own_repositories: OnceCell<BTreeSet<String>>,
    steps_left: Option<usize>,
}

impl Migration<'_> {
    fn completed_step(&mut self) -> std::result::Result<(), Failure> {
        if let Some(left) = &mut self.steps_left {
            *left = left.saturating_sub(1);
            if *left == 0 {
                return Err(Failure::Interrupted);
            }
        }
        Ok(())
    }
}
