//! Durable, task-owned runtime files live outside disposable Git checkouts.
use crate::lean::core::worktree::paths::{checkout_name, task_path_component};
use crate::lean::paths::{present, relocate};
use crate::lean::store::runtime_names::CheckoutIdentity;
use crate::lean::*;

/// Resolves a task's durable runtime root (`task-state/<owner>`) through the
/// runtime name registry. Returns `Ok(None)` when the task's checkout name is
/// not registered as owned by this task, so unknown directories are never
/// touched. Until migration moves legacy `task-state/<uuid>` directories, an
/// existing `task-state/<uuid>` directory is reused in place (including when
/// the task's effective checkout name is `<label>-<64 hex>`).
pub(in crate::lean::core) fn owner_directory(
    store: &Store,
    state: &Path,
    task: &Task,
) -> Result<Option<PathBuf>> {
    let Ok(checkout) = checkout_name(task) else {
        return Ok(None);
    };
    let expected = CheckoutIdentity::Task {
        plan: task.plan_id.clone(),
        task: task.id.clone(),
    };
    if store.checkout_identity(checkout)? != Some(expected) {
        return Ok(None);
    }
    let root = state.join("task-state");
    if let Ok(legacy_id) = task_path_component(&task.id)
        && legacy_id != checkout
    {
        let legacy = root.join(legacy_id);
        if present(&legacy)? {
            return Ok(Some(legacy));
        }
    }
    Ok(Some(root.join(checkout)))
}

pub(in crate::lean) fn directory(store: &Store, state: &Path, task: &Task) -> Result<PathBuf> {
    let owner = owner_directory(store, state, task)?.ok_or_else(|| {
        Error::Invalid(format!(
            "task {} has no valid registered checkout name",
            task.id
        ))
    })?;
    let root = state.join("task-state");
    let generation = owner.join(format!("g{}", task.input_generation));
    for path in [&root, &owner, &generation] {
        daemon::private_directory(path)?;
    }
    Ok(generation)
}

/// An approved task keeps only the generation that produced its result. A
/// generation directory is removed only when the approved one exists, and a
/// symlink or a name the runtime does not allocate is never touched.
pub(in crate::lean) fn prune_settled_generations(
    store: &Store,
    state: &Path,
    task: &Task,
) -> Result<()> {
    if task.status != tasks::status::APPROVED {
        return Ok(());
    }
    let Some(owner) = owner_directory(store, state, task)? else {
        return Ok(());
    };
    let keep = format!("g{}", task.input_generation);
    if !owner.join(&keep).is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(&owner)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let generation = name
            .strip_prefix('g')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if generation && name != keep && entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// What a round-end sweep removed from a task's runtime allocation.
#[derive(Debug, Default, PartialEq)]
pub(in crate::lean) struct Sweep {
    pub(in crate::lean) removed: Vec<PathBuf>,
    pub(in crate::lean) bytes: u64,
    pub(in crate::lean) errors: Vec<String>,
}

impl Sweep {
    /// What to tell the user; `None` when there was nothing to remove.
    pub(in crate::lean::core) fn removal_text(&self, task: &str, after: &str) -> Option<String> {
        if self.removed.is_empty() && self.errors.is_empty() {
            return None;
        }
        let mut text = format!(
            "Removed {} uncited runtime entr{} ({:.1} GB) for task {task} after {after}.",
            self.removed.len(),
            if self.removed.len() == 1 { "y" } else { "ies" },
            self.bytes as f64 / 1e9,
        );
        if !self.errors.is_empty() {
            text.push_str(&format!(" Could not remove: {}", self.errors.join("; ")));
        }
        Some(text)
    }
}

/// Which uncited entries a sweep removes.
#[derive(Clone, Copy, PartialEq)]
enum Remove {
    Everything,
    /// Loose files stay: they are small, and no later round can restore them.
    Directories,
}

/// Removes runtime entries that the settled round left uncited. An entry is
/// kept when the citation text names its exact path (absolute, or relative to
/// the task or generation directory); a file also when its name stands alone.
/// A directory needs the path, because names such as `base` or `old` are
/// ordinary words. A directory that only contains a cited path is descended so
/// its uncited siblings can go. An entry with anything modified at or after
/// `cutoff` (the settled round's start) is kept, so a round's own output
/// survives until the next round settles without citing it. Symlinks and names
/// outside `g<N>` are never touched. Failures are collected, not raised: a
/// sweep never fails a round.
pub(in crate::lean) fn sweep_uncited(
    store: &Store,
    state: &Path,
    task: &str,
    citations: &str,
    cutoff: std::time::SystemTime,
) -> Result<Sweep> {
    sweep_task(store, state, task, citations, cutoff, Remove::Everything)
}

/// Removes the uncited directories of an approved task. No later round would
/// remove what its last round wrote, such as a copy of the project with its
/// build output.
pub(in crate::lean::core) fn sweep_approved(
    core: &Core,
    task: &Task,
    cutoff: std::time::SystemTime,
) -> Result<Sweep> {
    if task.status != tasks::status::APPROVED || !has_directories(core, task)? {
        return Ok(Sweep::default());
    }
    let text = citations(core, task, "", "")?;
    let (store, state) = (&core.store, &core.state);
    sweep_task(store, state, &task.id, &text, cutoff, Remove::Directories)
}

/// Whether a generation of the task holds a directory, so that the texts of its
/// plan are only read when they can matter.
fn has_directories(core: &Core, task: &Task) -> Result<bool> {
    let Some(owner) = owner_directory(&core.store, &core.state, task)? else {
        return Ok(false);
    };
    if !present(&owner)? {
        return Ok(false);
    }
    for generation in std::fs::read_dir(owner)? {
        let generation = generation?;
        if !generation.file_type()?.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(generation.path())? {
            if entry?.file_type()?.is_dir() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn sweep_task(
    store: &Store,
    state: &Path,
    task: &str,
    citations: &str,
    cutoff: std::time::SystemTime,
    remove: Remove,
) -> Result<Sweep> {
    let mut sweep = Sweep::default();
    let Some(task) = store.task_by_id(task)? else {
        return Ok(sweep);
    };
    let Some(owner) = owner_directory(store, state, &task)? else {
        return Ok(sweep);
    };
    let entries = match std::fs::read_dir(&owner) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(sweep),
        Err(error) => return Err(error.into()),
    };
    let owner = Owner {
        former: store.former_paths(&owner)?,
        current: owner,
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let generation = name
            .strip_prefix('g')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if generation && entry.file_type()?.is_dir() {
            sweep_directory(&owner, &entry.path(), citations, cutoff, remove, &mut sweep);
        }
    }
    Ok(sweep)
}

struct Owner {
    current: PathBuf,
    former: Vec<PathBuf>,
}

fn sweep_directory(
    owner: &Owner,
    directory: &Path,
    citations: &str,
    cutoff: std::time::SystemTime,
    remove: Remove,
    sweep: &mut Sweep,
) {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            sweep
                .errors
                .push(format!("{}: {error}", directory.display()));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() || (remove == Remove::Directories && !kind.is_dir()) {
            continue;
        }
        let citation = cited(owner, &path, kind.is_dir(), citations);
        if citation.exact {
            continue;
        }
        if citation.ancestor && kind.is_dir() {
            sweep_directory(owner, &path, citations, cutoff, remove, sweep);
            continue;
        }
        let Some((newest, bytes)) = newest_modification(&path) else {
            continue;
        };
        if newest >= cutoff {
            continue;
        }
        let removed = if kind.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match removed {
            Ok(()) => {
                sweep.removed.push(path);
                sweep.bytes += bytes;
            }
            Err(error) => sweep.errors.push(format!("{}: {error}", path.display())),
        }
    }
}

#[derive(Default)]
struct Citation {
    exact: bool,
    ancestor: bool,
}

fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~' | '+' | '=' | '@')
}

fn cited(owner: &Owner, path: &Path, directory: bool, text: &str) -> Citation {
    let mut citation = Citation::default();
    let mut needles = vec![path.to_string_lossy().into_owned()];
    needles.extend(
        owner
            .former
            .iter()
            .filter_map(|former| relocate(path, &owner.current, former))
            .map(|former| former.to_string_lossy().into_owned()),
    );
    if let Ok(relative) = path.strip_prefix(&owner.current) {
        let mut components = relative.components();
        needles.push(relative.to_string_lossy().into_owned());
        components.next();
        let below = components.as_path().to_string_lossy().into_owned();
        if below.contains('/') {
            needles.push(below);
        } else if directory {
            scan(text, &below, After::Slash, &mut citation);
        }
    }
    for needle in &needles {
        scan(text, needle, After::Anything, &mut citation);
    }
    if directory {
        return citation;
    }
    if let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) {
        let mut standalone = Citation::default();
        scan(text, &name, After::Anything, &mut standalone);
        citation.exact |= standalone.exact;
    }
    citation
}

/// What has to follow a needle for it to count as a path.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Anything,
    /// Only the `/` tells a directory's name from an ordinary word.
    Slash,
}

/// Classifies every occurrence of `needle` that starts at a path boundary:
/// followed by `/` and more path text it is an ancestor of a cited path,
/// otherwise (end of text, punctuation or a trailing `/`) it is cited itself.
fn scan(text: &str, needle: &str, after: After, citation: &mut Citation) {
    if needle.is_empty() {
        return;
    }
    for (start, _) in text.match_indices(needle) {
        if text[..start].chars().next_back().is_some_and(is_path_char) {
            continue;
        }
        let rest = &text[start + needle.len()..];
        if after == After::Slash && !rest.starts_with('/') {
            continue;
        }
        let mut rest = rest.chars();
        match rest.next() {
            None => citation.exact = true,
            Some('/') => match rest.next() {
                Some(c) if is_path_char(c) && c != '/' => citation.ancestor = true,
                _ => citation.exact = true,
            },
            Some('.') | Some(',') => {
                if !rest.next().is_some_and(is_path_char) {
                    citation.exact = true;
                }
            }
            Some(c) if !is_path_char(c) => citation.exact = true,
            Some(_) => {}
        }
    }
}

/// The newest modification time and total size below `path`, without
/// following symlinks. `None` when anything cannot be inspected.
fn newest_modification(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let mut newest = metadata.modified().ok()?;
    let mut bytes = metadata.len();
    if metadata.is_dir() {
        for entry in std::fs::read_dir(path).ok()? {
            let (time, size) = newest_modification(&entry.ok()?.path())?;
            newest = newest.max(time);
            bytes += size;
        }
    }
    Some((newest, bytes))
}

/// Everything that can cite a task's runtime files once a round settles: the
/// round's report and verdict, the contracts, reports and verdicts of the
/// plan's tasks, and the task's evidence for its current inputs.
pub(in crate::lean) fn citations(
    core: &Core,
    task: &Task,
    report: &str,
    verdict: &str,
) -> Result<String> {
    let mut text = format!("{report}\n{verdict}\n");
    for other in core.store.plan(&task.plan_id)? {
        text.push_str(&other.spec.to_string());
        text.push('\n');
        for part in [&other.report, &other.result].into_iter().flatten() {
            text.push_str(part);
            text.push('\n');
        }
        for part in [&other.verdict, &other.feedback].into_iter().flatten() {
            text.push_str(&part.to_string());
            text.push('\n');
        }
    }
    for evidence in core
        .store
        .task_evidence_context(&task.id, task.input_generation)?
    {
        text.push_str(&core.store.evidence_text(&evidence)?);
        text.push('\n');
    }
    Ok(text)
}

fn former_directory(store: &Store, task: &Task, root: &Path) -> Result<Option<PathBuf>> {
    let mut former = store.former_paths(root)?;
    former.sort_by_key(|path| path.file_name() != Some(task.id.as_ref()));
    Ok(former.into_iter().next())
}

pub(in crate::lean) fn sources(core: &Core, task: &Task) -> Result<Vec<serde_json::Value>> {
    let mut pending = vec![task.clone()];
    let contract: tasks::TaskContract = serde_json::from_value(task.spec.clone())?;
    for id in contract.depends_on {
        if let Some(dependency) = core.store.task_in_plan_by_id(&task.plan_id, &id)? {
            pending.push(dependency);
        }
    }
    let conversation = core.store.plan_conversation(&task.plan_id)?;
    let mut visited = std::collections::BTreeSet::new();
    let mut sources = Vec::new();
    while let Some(owner) = pending.pop() {
        if !visited.insert(owner.id.clone()) {
            continue;
        }
        require(
            core.store.plan_conversation(&owner.plan_id)? == conversation,
            "runtime handoff belongs to another conversation",
        )?;
        let Some(root) = owner_directory(&core.store, &core.state, &owner)? else {
            continue;
        };
        if owner.id != task.id {
            let available = match root.symlink_metadata() {
                Ok(_) => {
                    daemon::private_directory(&root)?;
                    true
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => return Err(error.into()),
            };
            let mut source = json!({"task":owner.id,"directory":root,"available":available});
            if let Some(former) = former_directory(&core.store, &owner, &root)? {
                source["former_directory"] = json!(former);
            }
            sources.push(source);
        }
        let prior = {
            let db = core.store.db();
            let mut query = db.prepare("SELECT DISTINCT source_task FROM task_resume_results WHERE task_id=?1 AND generation<=?2 AND source_task<>?1")?;
            query
                .query_map(rusqlite::params![owner.id, owner.input_generation], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for id in prior {
            pending.push(
                core.store
                    .task_by_id(&id)?
                    .ok_or_else(|| Error::Invalid("runtime handoff source disappeared".into()))?,
            );
        }
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash;
    use crate::lean::core::migration;
    use rusqlite::params;
    use std::fs::read_dir;
    use std::time::{Duration, SystemTime};

    fn write(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"data").unwrap();
    }

    /// A runtime root as the runtime creates it: private, under `task-state`.
    fn task_state(state: &Path, name: &str) -> PathBuf {
        let root = state.join("task-state");
        let owner = root.join(name);
        daemon::private_directory(&root).unwrap();
        daemon::private_directory(&owner).unwrap();
        owner
    }

    fn registered(state: &Path) -> (Store, Task) {
        let store = Store::open(&state.join("core.db")).unwrap();
        let conversation = store
            .create_conversation(state.to_str().unwrap())
            .unwrap()
            .id;
        let spec = json!({
            "id":"t1","title":"Source","checkout_name":"fix-auth",
            "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],
            "goal":"Provide evidence","kind":"analysis","change_kind":"none"
        });
        let task = store.add_plan(&conversation, &[spec]).unwrap().remove(0);
        (store, task)
    }

    /// Runtime roots a task can have: the one under its checkout name, and
    /// the `task-state/<task id>` directory an earlier runtime made.
    fn both_layouts(check: impl Fn(&Path, &Store, &Task, &Path)) {
        for legacy in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path();
            let (store, task) = registered(state);
            let name = if legacy { &task.id } else { &task.checkout };
            check(state, &store, &task, &task_state(state, name));
        }
    }

    #[test]
    fn new_and_existing_task_state_directories_are_used_without_duplicates() {
        both_layouts(|state, store, task, owner| {
            assert_eq!(directory(store, state, task).unwrap(), owner.join("g0"));
            let owners = read_dir(state.join("task-state")).unwrap();
            assert_eq!(owners.count(), 1);
        });
    }

    #[test]
    fn a_task_with_a_long_legacy_checkout_name_keeps_its_task_state_directory() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let (store, mut task) = registered(state);
        let long = format!("fix-auth-{}", hash(task.id.as_bytes()));
        store
            .db()
            .execute(
                "UPDATE runtime_names SET target=name,name=?2 WHERE name=?1",
                params![task.checkout, long],
            )
            .unwrap();
        task.checkout = long;
        let owner = task_state(state, &task.id);
        assert_eq!(directory(&store, state, &task).unwrap(), owner.join("g0"));
        assert!(!state.join("task-state").join(&task.checkout).exists());
    }

    #[test]
    fn pruning_keeps_the_generation_that_produced_the_result() {
        both_layouts(|state, store, task, owner| {
            let mut task = task.clone();
            task.status = tasks::status::APPROVED.into();
            task.input_generation = 1;
            for generation in ["g0", "g1", "g2"] {
                write(&owner.join(generation).join("journal"));
            }
            prune_settled_generations(store, state, &task).unwrap();
            assert!(owner.join("g1/journal").exists());
            assert!(!owner.join("g0").exists());
            assert!(!owner.join("g2").exists());
        });
    }

    #[test]
    fn directories_the_registry_does_not_assign_to_the_task_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let (store, mut task) = registered(state);
        task.status = tasks::status::APPROVED.into();
        task.checkout = "unknown-0123456789ab".into();
        let owner = state.join("task-state").join(&task.checkout);
        write(&owner.join("g0/journal"));
        write(&owner.join("g1/journal"));
        assert!(directory(&store, state, &task).is_err());
        prune_settled_generations(&store, state, &task).unwrap();
        let cutoff = SystemTime::now() + Duration::from_secs(5);
        let sweep = sweep_uncited(&store, state, "unknown-task", "", cutoff).unwrap();
        assert_eq!(sweep, Sweep::default());
        assert!(owner.join("g0/journal").exists());
        assert!(owner.join("g1/journal").exists());
    }

    #[test]
    fn a_file_cited_by_its_former_path_survives_the_sweep_after_migration() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().canonicalize().unwrap();
        let (store, task) = registered(&state);
        store
            .db()
            .execute(
                "UPDATE runtime_names SET target=name,name=?2 WHERE name=?1",
                params![task.checkout, task.id],
            )
            .unwrap();
        let former = task_state(&state, &task.id).join("g0");
        write(&former.join("cited/log"));
        write(&former.join("uncited/log"));
        let budget = migration::Budget {
            limit: Duration::from_secs(600),
            stop_after: None,
        };
        assert!(migration::run(&store, &state, budget).unwrap().is_empty());
        let current = state.join("task-state").join(&task.checkout).join("g0");
        assert!(!former.exists());

        let citations = format!("See {}/cited/log", former.display());
        let cutoff = SystemTime::now() + Duration::from_secs(5);
        let sweep = sweep_uncited(&store, &state, &task.id, &citations, cutoff).unwrap();

        assert!(sweep.errors.is_empty(), "{:?}", sweep.errors);
        assert!(current.join("cited/log").exists());
        assert!(!current.join("uncited").exists());
    }

    #[test]
    fn sweep_keeps_cited_and_recent_entries_and_removes_the_rest() {
        both_layouts(sweeps_cited_fixture);
    }

    fn sweeps_cited_fixture(state: &Path, store: &Store, task: &Task, owner: &Path) {
        let generation = owner.join("g2");
        let scout = generation.join("scout");
        for run in ["run-1", "run-2", "run-3", "run-30", "named"] {
            write(&scout.join(run).join("journal"));
        }
        write(&generation.join("notes.txt"));
        write(&scout.join("run-4/reference/journal"));
        write(&scout.join("run-4/reference/summary.txt"));
        write(&owner.join("g1/old/journal"));
        write(&owner.join("notes/keep"));
        std::os::unix::fs::symlink(scout.join("run-1"), scout.join("link")).unwrap();
        let cutoff = SystemTime::now() + Duration::from_secs(5);
        let citations = format!(
            "Kept {}/run-2.\nSee `g2/scout/run-3/` and {}/run-4/reference/summary.txt; the named run, notes.txt.",
            scout.display(),
            scout.display()
        );
        let sweep = sweep_uncited(store, state, &task.id, &citations, cutoff).unwrap();
        assert!(sweep.errors.is_empty(), "{:?}", sweep.errors);
        assert!(!scout.join("run-1").exists());
        assert!(scout.join("run-2/journal").exists());
        assert!(scout.join("run-3/journal").exists());
        assert!(!scout.join("run-30").exists(), "run-3 must not cite run-30");
        assert!(
            !scout.join("named").exists(),
            "a word that is also a directory's name must not keep it"
        );
        assert!(
            generation.join("notes.txt").exists(),
            "a standalone name keeps a file"
        );
        assert!(scout.join("run-4/reference/summary.txt").exists());
        assert!(!scout.join("run-4/reference/journal").exists());
        assert!(!owner.join("g1/old").exists());
        assert!(owner.join("notes/keep").exists());
        assert!(std::fs::symlink_metadata(scout.join("link")).is_ok());
        assert_eq!(sweep.removed.len(), 5);
        // Five removed journals of four bytes each, plus directory metadata.
        assert!(sweep.bytes >= 20);
    }

    #[test]
    fn a_top_level_directory_is_cited_by_its_name_only_with_a_slash() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let (store, task) = registered(state);
        let generation = task_state(state, &task.checkout).join("g0");
        for name in ["base", "old", "logs", "copy"] {
            write(&generation.join(name).join("kept.txt"));
            write(&generation.join(name).join("target/build.o"));
        }
        let cutoff = SystemTime::now() + Duration::from_secs(5);
        let text = "The old base is right; see `logs/`, copy/kept.txt and visibility/base/.";
        let sweep = sweep_uncited(&store, state, &task.id, text, cutoff).unwrap();
        assert!(sweep.errors.is_empty(), "{:?}", sweep.errors);
        assert!(!generation.join("base").exists() && !generation.join("old").exists());
        assert!(generation.join("logs/target/build.o").exists());
        assert!(generation.join("copy/kept.txt").exists());
        assert!(!generation.join("copy/target").exists());
    }

    #[test]
    fn sweep_keeps_entries_modified_during_the_settled_round() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let cutoff = SystemTime::now() - Duration::from_secs(60);
        let (store, task) = registered(state);
        let owner = state.join("task-state").join(&task.checkout);
        let run = owner.join("g0/run-new/journal");
        write(&run);
        let sweep = sweep_uncited(&store, state, &task.id, "", cutoff).unwrap();
        assert!(sweep.removed.is_empty());
        assert!(run.exists());
    }

    #[test]
    fn runtime_sources_support_more_than_sixty_four_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let dependencies: Vec<_> = (0..70).map(|index| format!("source-{index}")).collect();
        let mut specs: Vec<_> = dependencies.iter().map(|id| json!({
            "id":id,"title":"Source","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Provide evidence","kind":"analysis","change_kind":"none"
        })).collect();
        specs.push(
            json!({"id":"consumer","title":"Consumer","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Assess evidence", "kind":"analysis",
            "change_kind":"none","depends_on":dependencies}),
        );
        let plan = core.store.add_plan(&conversation, &specs).unwrap();
        let consumer = plan
            .iter()
            .find(|task| task.spec["id"] == "consumer")
            .unwrap();
        let result = sources(&core, consumer).unwrap();
        assert_eq!(result.len(), 70);
        let owners: std::collections::BTreeSet<_> = result
            .iter()
            .map(|source| source["task"].as_str().unwrap())
            .collect();
        assert_eq!(owners.len(), 70);
    }

    #[test]
    #[ignore = "synthetic performance observation; run explicitly with --ignored --nocapture"]
    fn runtime_sweep_cost_and_retained_bytes_across_generations() {
        use std::time::Instant;

        for files_per_generation in [50usize, 250, 1_000] {
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path();
            let (store, task) = registered(state);
            let owner = state.join("task-state").join(&task.checkout);
            let mut citations = String::new();
            let mut expected_bytes = 0u64;
            for generation in 0..10 {
                let root = owner.join(format!("g{generation}")).join("scout");
                for file in 0..files_per_generation {
                    let path = root.join(format!("run-{file:05}")).join("journal.txt");
                    write(&path);
                    if file == generation % files_per_generation {
                        citations.push_str(&format!("{}\n", path.display()));
                        expected_bytes += 4;
                    }
                }
            }
            let started = Instant::now();
            let sweep = sweep_uncited(
                &store,
                state,
                &task.id,
                &citations,
                SystemTime::now() + Duration::from_secs(2),
            )
            .unwrap();
            let elapsed = started.elapsed();
            assert!(sweep.errors.is_empty(), "{:?}", sweep.errors);
            let retained_files = (0..10)
                .filter(|generation| {
                    owner
                        .join(format!("g{generation}"))
                        .join("scout")
                        .join(format!("run-{:05}", generation % files_per_generation))
                        .join("journal.txt")
                        .exists()
                })
                .count();
            assert_eq!(retained_files, 10);
            assert!(sweep.bytes >= ((files_per_generation * 10 - retained_files) * 4) as u64);
            println!(
                "generations=10 files_per_generation={files_per_generation} total_files={} citations=10 retained_files={retained_files} retained_payload_bytes={expected_bytes} removed_entries={} removed_bytes={} sweep_ms={}",
                files_per_generation * 10,
                sweep.removed.len(),
                sweep.bytes,
                elapsed.as_millis()
            );
        }
    }
}
