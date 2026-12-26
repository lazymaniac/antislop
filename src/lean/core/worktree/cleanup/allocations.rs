//! The checkouts and branches the runtime allocated for a set of tasks.
use super::checkout_kind;
use super::session::scratch_names;
use crate::lean::core::worktree::paths::worktree_directory;
use crate::lean::*;
use std::collections::BTreeSet;

/// A checkout, its branch, or what is left of either.
pub(in crate::lean::core) struct Allocation {
    pub path: PathBuf,
    pub branch: String,
    /// The index of the task that owns it; a scratch base has none.
    pub task: Option<usize>,
}

/// Matches registered runtime names only, so nothing else is ever listed.
pub(in crate::lean::core) fn allocations(
    store: &Store,
    state: &Path,
    project: Option<&Path>,
    tasks: &[Task],
) -> Result<Vec<Allocation>> {
    let directory = worktree_directory(state)?;
    let mut names = entry_names(&directory)?;
    for branch in project.map_or(Ok(Vec::new()), |project| {
        git::branches(project, "antislop/")
    })? {
        let name = branch.trim_start_matches("antislop/");
        names.extend(name.strip_prefix("combine-").map(str::to_owned));
        names.insert(name.to_owned());
    }
    let scratch = scratch_names(store, tasks)?;
    let mut found = Vec::new();
    for name in names {
        let task = owner(store, &name, tasks)?;
        let branch = match task {
            Some(_) => format!("antislop/{name}"),
            None if scratch.contains(&name) => format!("antislop/combine-{name}"),
            None => continue,
        };
        let path = directory.join(&name);
        found.push(Allocation { path, branch, task });
    }
    Ok(found)
}

fn owner(store: &Store, name: &str, tasks: &[Task]) -> Result<Option<usize>> {
    let identity = store.checkout_identity(name)?;
    Ok(identity.and_then(|identity| {
        let owns = |task: &Task| checkout_kind(&identity, task).is_some();
        tasks.iter().position(owns)
    }))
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
