use crate::lean::core::worktree::legacy::adopt_existing_checkouts;
use crate::lean::store::runtime_names::CheckoutIdentity;
use crate::lean::*;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;

/// Validate database task IDs before using them as path or branch components.
pub(in crate::lean) fn task_path_component(id: &str) -> Result<&str> {
    if id.len() < 8
        || id.starts_with("combine-")
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(Error::Invalid(format!(
            "invalid task ID {:?}: expected at least 8 ASCII letters, digits, hyphens or underscores, excluding reserved combine- prefix",
            id.chars().take(32).collect::<String>()
        )));
    }
    Ok(id)
}

/// Every turn for a task shares one checkout; input-specific results remain
/// recorded on the task rather than being encoded in its filesystem identity.
pub(in crate::lean) fn worktree_path(state: &Path, task: &Task) -> Result<PathBuf> {
    Ok(state.join("worktrees").join(checkout_name(task)?))
}

pub(in crate::lean) fn branch(task: &Task) -> Result<String> {
    Ok(format!("antislop/{}", checkout_name(task)?))
}

pub(in crate::lean) fn checkout_name(task: &Task) -> Result<&str> {
    let name = task.checkout.as_str();
    if name.is_empty()
        || name.starts_with("combine-")
        || name.contains("..")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(Error::Invalid(format!(
            "task {} has no valid registered checkout name",
            task.id
        )));
    }
    Ok(name)
}

pub(in crate::lean) fn worktree_branch(state: &Path, task: &Task) -> Result<String> {
    let path = worktree_path(state, task)?;
    let expected = branch(task)?;
    if path.exists() {
        let actual = git::worktree_branch(&path)?;
        require(
            actual == expected,
            &format!("task worktree is on {actual}; expected {expected}"),
        )?;
    }
    Ok(expected)
}

/// Removes `task_id`'s review and observation checkouts and their branches.
/// With `keep`, only the older checkouts of `keep`'s own kind go: a session
/// that worked in one is replaced when its next turn needs another
/// directory, while the worker still works in its observation checkout when
/// the reviewer gets a new review one.
#[cfg(test)]
pub(in crate::lean) fn release_views(
    store: &Store,
    state: &Path,
    task_id: &str,
    keep: Option<&Path>,
) -> Result<()> {
    for path in task_view_paths(store, state, task_id, keep)? {
        release_view(&path)?;
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::lean) fn task_view_paths(
    store: &Store,
    state: &Path,
    task_id: &str,
    keep: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    task_path_component(task_id)?;
    let directory = worktree_directory(state)?;
    if !directory.exists() {
        return Ok(vec![]);
    }
    let kept_kind = keep
        .and_then(|path| path.file_name()?.to_str())
        .map(|name| view_task_and_kind(store, name))
        .transpose()?
        .flatten()
        .filter(|(task, _)| task == task_id)
        .map(|(_, kind)| kind);
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if keep == Some(path.as_path()) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some((owner_task, kind)) = view_task_and_kind(store, &name)?
            && owner_task == task_id
            && kept_kind.as_deref().is_none_or(|kept| kept == kind)
        {
            paths.push(path);
        }
    }
    Ok(paths)
}

pub(in crate::lean) fn release_view(path: &Path) -> Result<()> {
    require(
        !fs::symlink_metadata(path)?.file_type().is_symlink(),
        "task view path is a symlink; preserved",
    )?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::Invalid("invalid worktree name".into()))?;
    let project = git::worktree_project(path)?;
    git::remove_clean_view(&project, path, &format!("antislop/{name}"))
}

pub(super) fn conversation_repositories(store: &Store) -> Result<BTreeSet<PathBuf>> {
    Ok(store
        .conversations()?
        .into_iter()
        .map(|conversation| PathBuf::from(conversation.project))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|project| git::is_repository(project))
        .collect())
}

pub(super) fn is_foreign_checkout(store: &Store, task: &Task, path: &Path) -> Result<bool> {
    let conversation = store.plan_conversation(&task.plan_id)?;
    let expected = PathBuf::from(store.conversation(&conversation)?.project);
    let Ok(expected) = git::worktree_project(&expected).and_then(|p| Ok(p.canonicalize()?)) else {
        return Ok(true);
    };
    let Ok(actual) = git::worktree_project(path).and_then(|p| Ok(p.canonicalize()?)) else {
        return Ok(true);
    };
    Ok(actual != expected)
}

/// Views a restart finds for tasks that are settled or gone, their branches
/// left without a checkout, and the worktree records whose directories were
/// removed by hand.
pub(in crate::lean) fn release_settled_views(store: &Store, state: &Path) -> Result<()> {
    worktree_directory(state)?;
    adopt_existing_checkouts(store, state)?;
    let projects = release_settled_view_checkouts(store, state)?;
    release_writer_checkouts(store, state)?;
    prune_settled_view_branches(store, projects)
}

fn release_settled_view_checkouts(store: &Store, state: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut projects = conversation_repositories(store)?;
    for name in checkout_directories(state)? {
        let path = state.join("worktrees").join(&name);
        if store.repair_pending(&path) {
            continue;
        }
        let Some((task, _)) = view_task_and_kind(store, &name)? else {
            continue;
        };
        let task = store.task_by_id(&task)?;
        if let Some(task) = &task
            && is_foreign_checkout(store, task, &path)?
        {
            continue;
        }
        if let Ok(project) = git::worktree_project(&path) {
            projects.insert(project);
        }
        if task.is_none_or(|task| settled_task(&task)) {
            let _ = release_view(&path);
        }
    }
    Ok(projects)
}

pub(in crate::lean) fn prune_worktrees(store: &Store, project: &Path) -> Result<()> {
    if !store.may_prune(project) {
        return Ok(());
    }
    git::ok(project, &["worktree", "prune"]).map(|_| ())
}

fn prune_settled_view_branches(store: &Store, projects: BTreeSet<PathBuf>) -> Result<()> {
    for project in projects {
        let _ = prune_worktrees(store, &project);
        for branch in git::branches(&project, "antislop/").unwrap_or_default() {
            let Some(name) = branch.strip_prefix("antislop/") else {
                continue;
            };
            if let Some((task, _)) = view_task_and_kind(store, name)?
                && settled(store, &task)?
            {
                // Git refuses to delete a branch a worktree still has out.
                let _ = git::delete_branch(&project, &branch);
            }
        }
    }
    Ok(())
}

fn view_task_and_kind(store: &Store, name: &str) -> Result<Option<(String, String)>> {
    Ok(match store.checkout_identity(name)? {
        Some(CheckoutIdentity::View { task, kind, .. }) => Some((task, kind)),
        _ => None,
    })
}

fn settled_task(task: &Task) -> bool {
    matches!(
        task.status.as_str(),
        status::APPROVED | status::CANCELLED | status::SKIPPED | status::STALE | "superseded"
    )
}

/// A task that will not run in its current generation again; a later run
/// makes its own views.
fn settled(store: &Store, task: &str) -> Result<bool> {
    Ok(store
        .task_by_id(task)?
        .is_none_or(|task| settled_task(&task)))
}

/// A writer's checkout of a generation the task has left, or of a task that
/// will not run again, holds no work its branch lacks once it is clean: the
/// directory (with its build output) goes and the branch keeps the commits.
/// The current generation stays, since the task may continue in it.
fn release_writer_checkouts(store: &Store, state: &Path) -> Result<()> {
    for name in checkout_directories(state)? {
        release_writer_checkout(store, &state.join("worktrees").join(&name), &name)?;
    }
    Ok(())
}

fn release_writer_checkout(store: &Store, path: &Path, name: &str) -> Result<()> {
    if store.repair_pending(path) {
        return Ok(());
    }
    let Some(task) = task_done_with_writer(store, name)? else {
        return Ok(());
    };
    let branch = format!("antislop/{name}");
    if is_foreign_checkout(store, &task, path)?
        || !git::worktree_branch(path).is_ok_and(|actual| actual == branch)
        || !git::is_clean(path)
    {
        return Ok(());
    }
    if let Ok(project) = git::worktree_project(path) {
        let outputs = store.artifact_output_history(&task)?;
        git::remove_clean_writer(&project, path, &branch, &outputs)?;
    }
    Ok(())
}

fn task_done_with_writer(store: &Store, name: &str) -> Result<Option<Task>> {
    let replaced = |task: &Task| matches!(task.status.as_str(), status::STALE | "superseded");
    Ok(match store.checkout_identity(name)? {
        Some(CheckoutIdentity::Task { plan, task }) => store.task_by_id(&task)?.filter(|task| {
            task.plan_id == plan && (task.status == status::APPROVED || replaced(task))
        }),
        Some(CheckoutIdentity::Writer { task, generation }) => store
            .task_by_id(&task)?
            .filter(|task| generation < task.input_generation || replaced(task)),
        _ => None,
    })
}

pub(in crate::lean) fn checkout_directories(state: &Path) -> Result<BTreeSet<String>> {
    let Ok(entries) = fs::read_dir(worktree_directory(state)?) else {
        return Ok(BTreeSet::new());
    };
    Ok(entries
        .flatten()
        .filter(|entry| {
            fs::symlink_metadata(entry.path())
                .is_ok_and(|metadata| !metadata.file_type().is_symlink())
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect())
}

pub(in crate::lean) fn worktree_directory(state: &Path) -> Result<PathBuf> {
    let directory = state.join("worktrees");
    match fs::symlink_metadata(&directory) {
        Ok(metadata) => require(
            !metadata.file_type().is_symlink(),
            "runtime worktree directory is a symlink; preserved",
        )?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(directory)
}
