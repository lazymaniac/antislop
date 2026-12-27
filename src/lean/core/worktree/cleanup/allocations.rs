//! The checkouts and branches the runtime allocated for a set of tasks.
use super::checkout_kind;
use crate::lean::core::plan::helpers::legacy_base_name;
use crate::lean::core::worktree::paths::{task_path_component, worktree_directory};
use crate::lean::store::runtime_names::{CheckoutIdentity, Namespace};
use crate::lean::*;
use std::collections::{BTreeSet, HashSet};

/// A checkout, its branch, or what is left of either.
pub(in crate::lean::core) struct Allocation {
    pub path: PathBuf,
    pub branch: String,
    /// The index of the task that owns it; a scratch base has none.
    pub task: Option<usize>,
}

/// Decides what a name was allocated for, so that cleanup and deletion of a
/// session release the same checkouts and branches.
pub(super) struct Names<'a> {
    directory: PathBuf,
    pub tasks: &'a [Task],
    scratch: HashSet<String>,
}

impl<'a> Names<'a> {
    pub(super) fn of(store: &Store, state: &Path, tasks: &'a [Task]) -> Result<Self> {
        Ok(Self {
            directory: worktree_directory(state)?,
            tasks,
            scratch: scratch_names(store, tasks)?,
        })
    }

    /// `None` when the name belongs to none of the tasks.
    pub(super) fn allocation(&self, store: &Store, name: &str) -> Result<Option<Allocation>> {
        let identity = store.checkout_identity(name)?;
        let task = identity.and_then(|identity| {
            let owns = |task: &Task| checkout_kind(&identity, task).is_some();
            self.tasks.iter().position(owns)
        });
        let branch = match task {
            Some(_) => format!("antislop/{name}"),
            None if self.scratch.contains(name) => format!("antislop/combine-{name}"),
            None => return Ok(None),
        };
        let path = self.directory.join(name);
        Ok(Some(Allocation { path, branch, task }))
    }

    pub(super) fn owns_branch(&self, store: &Store, branch: &str) -> Result<bool> {
        for name in names_of_branch(branch) {
            let found = self.allocation(store, name)?;
            if found.is_some_and(|found| found.branch == branch) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A task's name from an earlier version can start with `combine-` too, so both
/// readings are possible.
fn names_of_branch(branch: &str) -> impl Iterator<Item = &str> {
    let name = branch.strip_prefix("antislop/").unwrap_or(branch);
    [Some(name), name.strip_prefix("combine-")]
        .into_iter()
        .flatten()
}

/// Only looks names up: a cleanup is retried every second, so it must neither
/// register a row nor start Git for a task that never had a scratch checkout.
fn scratch_names(store: &Store, tasks: &[Task]) -> Result<HashSet<String>> {
    let mut names = HashSet::new();
    for task in tasks {
        task_path_component(&task.id)?;
        if let Some(spec) = task.spec["id"].as_str() {
            let identity = CheckoutIdentity::base(&task.plan_id, spec);
            let registered = store.runtime_name_of(Namespace::Checkout, &identity)?;
            names.insert(
                registered
                    .map_or_else(|| legacy_base_name(&task.plan_id, spec), |owner| owner.name),
            );
        }
    }
    Ok(names)
}

/// Matches registered runtime names only, so nothing else is ever listed.
pub(in crate::lean::core) fn allocations(
    store: &Store,
    state: &Path,
    project: Option<&Path>,
    tasks: &[Task],
) -> Result<Vec<Allocation>> {
    let owned = Names::of(store, state, tasks)?;
    let mut names = entry_names(&owned.directory)?;
    if let Some(project) = project {
        for branch in git::branches(project, "antislop/")? {
            names.extend(names_of_branch(&branch).map(str::to_owned));
        }
    }
    names
        .iter()
        .filter_map(|name| owned.allocation(store, name).transpose())
        .collect()
}

/// The names in `directory`; none when it does not exist.
pub(in crate::lean::core) fn entry_names(directory: &Path) -> Result<BTreeSet<String>> {
    match std::fs::read_dir(directory) {
        Ok(entries) => entries
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.into()),
    }
}
