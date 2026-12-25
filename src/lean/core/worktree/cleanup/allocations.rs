//! The checkouts and branches the runtime allocated for a set of tasks.
use super::checkout_kind_for_task;
use crate::lean::core::plan::helpers::writer_base_scratch;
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

/// Matches exact runtime names only, so nothing else is ever listed.
pub(in crate::lean::core) fn allocations(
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
    Ok(names
        .into_iter()
        .filter_map(|name| allocation(state, directory.join(&name), &name, tasks))
        .collect())
}

fn allocation(state: &Path, path: PathBuf, name: &str, tasks: &[Task]) -> Option<Allocation> {
    let task = tasks
        .iter()
        .position(|task| checkout_kind_for_task(state, name, task).is_some());
    let scratch = || {
        tasks.iter().any(|task| {
            task.spec["id"]
                .as_str()
                .is_some_and(|id| writer_base_scratch(state, &task.plan_id, id) == path)
        })
    };
    let branch = match task {
        Some(_) => format!("antislop/{name}"),
        None if scratch() => format!("antislop/combine-{name}"),
        None => return None,
    };
    Some(Allocation { path, branch, task })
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
