use crate::lean::store::runtime_names::{self, CheckoutIdentity, Namespace};
use crate::lean::*;
use rusqlite::OptionalExtension;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::str::FromStr;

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
        .map(|name| view_owner(store, name))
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
        if let Some((owner_task, kind)) = view_owner(store, &name)?
            && owner_task == task_id
            && kept_kind.as_deref().is_none_or(|kept| kept == kind)
        {
            paths.push(path);
        }
    }
    Ok(paths)
}

#[cfg(test)]
fn view_owner(store: &Store, name: &str) -> Result<Option<(String, String)>> {
    let Some(owner) = store.runtime_name_owner(Namespace::Checkout, name)? else {
        return Ok(None);
    };
    match CheckoutIdentity::decode(&owner.identity) {
        Some(CheckoutIdentity::View { task, kind, .. }) => Ok(Some((task, kind))),
        _ => Ok(None),
    }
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

enum LegacyCheckout<'a> {
    View {
        task: &'a str,
        kind: &'static str,
        generation: i64,
        round: u32,
    },
    Writer {
        task: &'a str,
        generation: i64,
    },
}

fn parse_digits<T: FromStr>(text: &str) -> Option<T> {
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

/// One-time exact parsing of legacy checkout and branch names for adoption into
/// the runtime name registry. No other code parses identities out of names.
fn parse_legacy_checkout_name(name: &str) -> Option<LegacyCheckout<'_>> {
    if let Some((task, rest)) = name.rsplit_once("-review-g") {
        task_path_component(task).ok()?;
        let (generation, round) = rest.split_once('-')?;
        return Some(LegacyCheckout::View {
            task,
            kind: "review",
            generation: parse_digits(generation)?,
            round: parse_digits(round)?,
        });
    }
    if let Some((task, generation)) = name.rsplit_once("-observation-g") {
        task_path_component(task).ok()?;
        return Some(LegacyCheckout::View {
            task,
            kind: "observation",
            generation: parse_digits(generation)?,
            round: 0,
        });
    }
    if let Some((task, generation)) = name.rsplit_once("-g") {
        if task.starts_with("resume-") {
            return None;
        }
        task_path_component(task).ok()?;
        return Some(LegacyCheckout::Writer {
            task,
            generation: parse_digits(generation)?,
        });
    }
    None
}

/// Adopt existing legacy view and per-generation writer checkouts (and branches
/// left without a directory) before any cleanup uses the registry. Only names
/// whose task exists in this database are adopted.
pub(in crate::lean) fn adopt_existing_checkouts(store: &Store, state: &Path) -> Result<()> {
    let mut candidates = checkout_directories(state)?;
    for project in conversation_repositories(store)? {
        let branches = git::branches(&project, "antislop/").unwrap_or_default();
        candidates.extend(branch_checkout_names(&branches).map(str::to_owned));
    }
    adopt_checkouts(store, candidates)
}

pub(in crate::lean) fn branch_checkout_names<'a>(
    branches: impl IntoIterator<Item = &'a String>,
) -> impl Iterator<Item = &'a str> {
    branches
        .into_iter()
        .filter_map(|branch| branch.strip_prefix("antislop/"))
}

pub(in crate::lean) fn checkout_directories(state: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let directory = worktree_directory(state)?;
    if let Ok(entries) = fs::read_dir(&directory) {
        for entry in entries.flatten() {
            let path = entry.path();
            if fs::symlink_metadata(&path)
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(true)
            {
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                names.insert(name.to_owned());
            }
        }
    }
    Ok(names)
}

pub(in crate::lean) fn adopt_checkouts(store: &Store, candidates: BTreeSet<String>) -> Result<()> {
    let parseable: Vec<String> = candidates
        .into_iter()
        .filter(|name| parse_legacy_checkout_name(name).is_some())
        .collect();
    if parseable.is_empty() {
        return Ok(());
    }
    let mut db = store.db();
    let tx = db.transaction()?;
    for name in &parseable {
        if runtime_names::owner(&tx, Namespace::Checkout, name)?.is_some() {
            continue;
        }
        let Some(parsed) = parse_legacy_checkout_name(name) else {
            continue;
        };
        let task_id = match &parsed {
            LegacyCheckout::View { task, .. } | LegacyCheckout::Writer { task, .. } => *task,
        };
        let spec_text: Option<String> = tx
            .query_row("SELECT spec FROM tasks WHERE id=?1", [task_id], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(spec_text) = spec_text else {
            continue;
        };
        match parsed {
            LegacyCheckout::View {
                task,
                kind,
                generation,
                round,
            } => {
                let identity = CheckoutIdentity::view(task, kind, generation, round);
                runtime_names::adopt(&tx, Namespace::Checkout, &identity, name, Some(kind))?;
            }
            LegacyCheckout::Writer { task, generation } => {
                let label = serde_json::from_str::<Value>(&spec_text)
                    .ok()
                    .and_then(|spec| {
                        spec.get("checkout_name")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    });
                let identity = CheckoutIdentity::writer(task, generation);
                runtime_names::adopt(&tx, Namespace::Checkout, &identity, name, label.as_deref())?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn conversation_repositories(store: &Store) -> Result<BTreeSet<PathBuf>> {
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
    if let Ok(entries) = fs::read_dir(state.join("worktrees")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if fs::symlink_metadata(&path)
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(true)
                || store.repair_pending(&path)
            {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(task_id) = view_task(store, &name)? else {
                continue;
            };
            if let Some(task) = store.task_by_id(&task_id)? {
                if is_foreign_checkout(store, &task, &path)? {
                    continue;
                }
                if let Ok(project) = git::worktree_project(&path) {
                    projects.insert(project);
                }
                if settled_task(&task) {
                    let _ = release_view(&path);
                }
            } else {
                if let Ok(project) = git::worktree_project(&path) {
                    projects.insert(project);
                }
                let _ = release_view(&path);
            }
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
            if let Some(task) = view_task(store, name)?
                && settled(store, &task)?
            {
                // Git refuses to delete a branch a worktree still has out.
                let _ = git::delete_branch(&project, &branch);
            }
        }
    }
    Ok(())
}

fn view_task(store: &Store, name: &str) -> Result<Option<String>> {
    let Some(owner) = store.runtime_name_owner(Namespace::Checkout, name)? else {
        return Ok(None);
    };
    match CheckoutIdentity::decode(&owner.identity) {
        Some(CheckoutIdentity::View { task, .. }) => Ok(Some(task)),
        _ => Ok(None),
    }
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

enum WriterOwner {
    Task { plan: String, task: String },
    Generation { task: String, generation: i64 },
}

fn writer_checkout_id(store: &Store, name: &str) -> Result<Option<WriterOwner>> {
    let Some(owner) = store.runtime_name_owner(Namespace::Checkout, name)? else {
        return Ok(None);
    };
    match CheckoutIdentity::decode(&owner.identity) {
        Some(CheckoutIdentity::Task { plan, task }) => Ok(Some(WriterOwner::Task { plan, task })),
        Some(CheckoutIdentity::Writer { task, generation }) => {
            Ok(Some(WriterOwner::Generation { task, generation }))
        }
        _ => Ok(None),
    }
}

/// A writer's checkout of a generation the task has left, or of a task that
/// will not run again, holds no work its branch lacks once it is clean: the
/// directory (with its build output) goes and the branch keeps the commits.
/// The current generation stays, since the task may continue in it.
fn release_writer_checkouts(store: &Store, state: &Path) -> Result<()> {
    let Ok(entries) = fs::read_dir(state.join("worktrees")) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        release_writer_checkout(store, entry.path())?;
    }
    Ok(())
}

fn release_writer_checkout(store: &Store, path: PathBuf) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return Ok(());
    };
    if metadata.file_type().is_symlink() || store.repair_pending(&path) {
        return Ok(());
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    let (task, left) = match writer_checkout_id(store, name)? {
        Some(WriterOwner::Task { plan, task }) => {
            let Some(task) = store.task_by_id(&task)? else {
                return Ok(());
            };
            if task.plan_id != plan {
                return Ok(());
            }
            let settled = matches!(
                task.status.as_str(),
                status::APPROVED | status::STALE | "superseded"
            );
            (task, settled)
        }
        Some(WriterOwner::Generation { task, generation }) => {
            let Some(task) = store.task_by_id(&task)? else {
                return Ok(());
            };
            let left = generation < task.input_generation
                || matches!(task.status.as_str(), status::STALE | "superseded");
            (task, left)
        }
        None => return Ok(()),
    };
    if !left
        || is_foreign_checkout(store, &task, &path)?
        || !writer_checkout_is_clean(store, &path, name)?
    {
        return Ok(());
    }
    if let Ok(project) = git::worktree_project(&path) {
        git::remove_clean_writer(
            &project,
            &path,
            &format!("antislop/{name}"),
            &store.artifact_output_history(&task)?,
        )?;
    }
    Ok(())
}

fn writer_checkout_is_clean(store: &Store, path: &Path, name: &str) -> Result<bool> {
    let Ok(branch) = git::worktree_branch(path) else {
        return Ok(false);
    };
    let Some(branch_name) = branch.strip_prefix("antislop/") else {
        return Ok(false);
    };
    Ok(branch_name == name
        && store
            .runtime_name_owner(Namespace::Checkout, branch_name)?
            .is_some()
        && git::is_clean(path))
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
