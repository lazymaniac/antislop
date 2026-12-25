use crate::hash;
use crate::lean::core::plan::helpers::legacy_base_name;
use crate::lean::core::worktree::paths::{
    adopt_checkouts, branch_checkout_names, checkout_directories, task_path_component,
    worktree_directory,
};
use crate::lean::paths::{present, project_identity};
use crate::lean::store::runtime_moves::{PendingName, RuntimeMove};
use crate::lean::store::runtime_names::{
    self, CheckoutIdentity, Namespace, session_branch_identity,
};
use crate::lean::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::rc::Rc;
use std::time::{Duration, Instant};

mod queue;
mod relocation;
mod sessions;
#[cfg(test)]
mod tests;
use queue::{Resource, resources};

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

#[derive(Debug)]
pub(in crate::lean) struct Report {
    pub conversation: Option<String>,
    pub text: String,
}

pub(super) fn announce(core: &Core, reports: Vec<Report>) {
    for report in reports {
        match report
            .conversation
            .filter(|id| core.store.conversation(id).is_ok())
        {
            Some(conversation) => core.notice(&conversation, &report.text),
            None => eprintln!("antislop: {}", report.text),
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
    let mut pending = resources(store.pending_runtime_names()?);
    pending.retain(|resource| !migration.waits_for_repair(resource));
    let mut queue: Vec<(bool, Resource)> = pending
        .into_iter()
        .map(|resource| (migration.half_moved(&resource).unwrap_or(false), resource))
        .collect();
    queue.sort_by_key(|(half_moved, _)| !half_moved);
    let mut refusals = Refusals::new();
    for (index, (half_moved, resource)) in queue.iter().enumerate() {
        if !half_moved && started.elapsed() >= budget.limit {
            reports.extend(migration.remaining(&queue[index..])?);
            break;
        }
        migration.attempt(resource, &mut refusals)?;
    }
    migration.settle_sessions(&mut reports)?;
    reports.extend(refusals.into_iter().map(refused));
    Ok(reports)
}

fn interrupted() -> Error {
    Error::Invalid("migration interrupted".into())
}

type Refusals = BTreeMap<(Option<String>, String), Vec<String>>;

fn refused(((conversation, detail), names): ((Option<String>, String), Vec<String>)) -> Report {
    let (subject, kept) = match names.as_slice() {
        [name] => (name.clone(), "it keeps its name"),
        _ => (
            format!(
                "{} and {} other runtime resources",
                names[0],
                names.len() - 1
            ),
            "they keep their names",
        ),
    };
    Report {
        conversation,
        text: format!("could not rename {subject}: {detail}; {kept} and the next start retries"),
    }
}

fn unadopted(failure: String) -> Report {
    Report {
        conversation: None,
        text: format!(
            "could not register runtime resources found on disk: {failure}; they keep their \
             names and the next start retries"
        ),
    }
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

struct Repository {
    root: Option<PathBuf>,
    identity: Option<String>,
    branches: BTreeSet<String>,
    checked_out: BTreeMap<String, PathBuf>,
    histories: BTreeMap<String, String>,
}

impl Repository {
    fn read(project: &Path) -> Result<Self> {
        let project = project.canonicalize().map_err(|error| {
            Error::Invalid(format!(
                "project {} is unavailable: {error}",
                project.display()
            ))
        })?;
        if !project
            .ancestors()
            .any(|path| path.join(".git").symlink_metadata().is_ok())
        {
            return Ok(Self {
                root: None,
                identity: None,
                branches: BTreeSet::new(),
                checked_out: BTreeMap::new(),
                histories: BTreeMap::new(),
            });
        }
        let root = git::worktree_project(&project)?.canonicalize()?;
        Ok(Self {
            identity: Some(project_identity(&root)?),
            branches: git::branches(&root, "")?.into_iter().collect(),
            checked_out: git::checked_out_branches(&root)?,
            histories: git::view_history_commits(&root)?,
            root: Some(root),
        })
    }

    fn root(&self) -> Result<&Path> {
        self.root
            .as_deref()
            .ok_or_else(|| Error::Invalid("the project is not a Git repository".into()))
    }
}

struct Checkout {
    from: PathBuf,
    to: PathBuf,
    old: String,
    new: String,
    repository: Rc<Repository>,
}

struct Found {
    at_old: bool,
    at_new: bool,
    old_branch: bool,
    new_branch: bool,
}

struct Records {
    sources: Vec<PathBuf>,
    to: PathBuf,
}

impl Records {
    fn source(&self) -> Result<Option<&Path>> {
        if let Some(root) = self.to.parent() {
            refuse_symlink(root)?;
        }
        let mut found = None;
        for source in &self.sources {
            if !present(source)? {
                continue;
            }
            refuse_symlink(source)?;
            require(
                found.replace(source.as_path()).is_none(),
                &format!("{} has a second copy", source.display()),
            )?;
        }
        if found.is_some() {
            require(!present(&self.to)?, &occupied(&self.to))?;
        }
        Ok(found)
    }

    fn already_renamed(&self) -> Result<bool> {
        for source in &self.sources {
            if present(source)? {
                return Ok(false);
            }
        }
        present(&self.to)
    }
}

enum Step {
    Worktree,
    Branch,
    Records(PathBuf),
}

fn branch_prefix(identity: &str) -> Result<&'static str> {
    match CheckoutIdentity::decode(identity) {
        Some(CheckoutIdentity::Base { .. } | CheckoutIdentity::Resume { .. }) => {
            Ok("antislop/combine-")
        }
        Some(_) => Ok("antislop/"),
        None => Err(Error::Invalid("unreadable registry identity".into())),
    }
}

fn occupied(path: &Path) -> String {
    format!("the new path {} is occupied", path.display())
}

fn refuse_symlink(path: &Path) -> Result<()> {
    require(
        !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()),
        &format!("{} is a symlink", path.display()),
    )
}

fn inspect(checkout: &Checkout) -> Result<Found> {
    let Checkout {
        from,
        to,
        old,
        new,
        repository,
    } = checkout;
    refuse_symlink(from)?;
    refuse_symlink(to)?;
    let found = Found {
        at_old: present(from)?,
        at_new: present(to)?,
        old_branch: repository.branches.contains(old),
        new_branch: repository.branches.contains(new),
    };
    require(!(found.at_old && found.at_new), &occupied(to))?;
    require(
        !(found.old_branch && found.new_branch),
        &format!("both {old} and {new} exist; nothing was changed"),
    )?;
    let directory = if found.at_old { from } else { to };
    if found.at_old || found.at_new {
        inspect_directory(checkout, directory)?;
    }
    if let Some(at) = repository.checked_out.get(&format!("refs/heads/{old}")) {
        require(
            at == from || at == to,
            &format!("{old} is checked out at {}", at.display()),
        )?;
    }
    Ok(found)
}

fn require_repository(repository: &Repository, directory: &Path) -> Result<()> {
    let shown = directory.display();
    let project = git::worktree_project(directory)
        .and_then(|project| Ok(project.canonicalize()?))
        .map_err(|error| Error::Invalid(format!("{shown} cannot be inspected: {error}")))?;
    require(
        repository.root.as_ref() == Some(&project),
        &format!("{shown} belongs to another repository"),
    )
}

fn checked_out_branch(directory: &Path) -> Result<String> {
    git::worktree_branch(directory).map_err(|error| {
        let shown = directory.display();
        Error::Invalid(format!("{shown} has a detached HEAD or no branch: {error}"))
    })
}

fn inspect_directory(checkout: &Checkout, directory: &Path) -> Result<()> {
    require_repository(&checkout.repository, directory)?;
    let shown = directory.display();
    let branch = checked_out_branch(directory)?;
    require(
        branch == checkout.old || branch == checkout.new,
        &format!("{shown} is on branch {branch}, not {}", checkout.old),
    )?;
    require(
        checkout.repository.branches.contains(&branch),
        &format!("branch {branch} of {shown} is missing"),
    )
}

struct Migration<'a> {
    store: &'a Store,
    state: &'a Path,
    repositories: BTreeMap<String, Rc<Repository>>,
    steps_left: Option<usize>,
}

impl Migration<'_> {
    fn repository(&mut self, project: &str) -> Result<Rc<Repository>> {
        if let Some(repository) = self.repositories.get(project) {
            return Ok(repository.clone());
        }
        let repository = Rc::new(Repository::read(Path::new(project))?);
        self.repositories
            .insert(project.to_owned(), repository.clone());
        Ok(repository)
    }

    fn owning_repository(&mut self, conversation: Option<&str>) -> Result<Rc<Repository>> {
        match conversation {
            Some(conversation) => {
                let project = self.store.conversation(conversation)?.project;
                self.project_repository(&project)
            }
            None => self.recorded_repository(None),
        }
    }

    fn project_repository(&mut self, project: &str) -> Result<Rc<Repository>> {
        let unavailable = match self.repository(project) {
            Ok(repository) => return Ok(repository),
            Err(error) => error,
        };
        if present(Path::new(project))? {
            return Err(unavailable);
        }
        match self.store.repository_id(project)? {
            Some(identity) => self
                .recorded_repository(Some(&identity))
                .map_err(|_| unavailable),
            None => Err(unavailable),
        }
    }

    fn recorded_repository(&mut self, wanted: Option<&str>) -> Result<Rc<Repository>> {
        let mut unreadable = None;
        for (project, identity) in self.store.recorded_projects()? {
            if wanted.is_some_and(|wanted| wanted != identity) {
                continue;
            }
            match self.repository(&project) {
                Ok(repository) if repository.identity.as_ref() == Some(&identity) => {
                    return Ok(repository);
                }
                Ok(_) => {}
                Err(error) => unreadable = Some(error),
            }
        }
        Err(unreadable.unwrap_or_else(|| {
            Error::Invalid("no repository is recorded for this deleted session".into())
        }))
    }

    fn conversation(&self, resource: &Resource) -> Result<Option<String>> {
        match resource {
            Resource::Name(pending) => self.owner(pending),
            Resource::Session(conversation) => Ok(Some(conversation.clone())),
        }
    }

    fn owner(&self, pending: &PendingName) -> Result<Option<String>> {
        if pending.namespace == Namespace::Plan {
            return self
                .store
                .runtime_conversation(Some(&pending.identity), None);
        }
        match CheckoutIdentity::decode(&pending.identity) {
            Some(CheckoutIdentity::Task { plan, .. } | CheckoutIdentity::Base { plan, .. }) => {
                self.store.runtime_conversation(Some(&plan), None)
            }
            Some(
                CheckoutIdentity::Writer { task, .. }
                | CheckoutIdentity::Resume { task, .. }
                | CheckoutIdentity::View { task, .. },
            ) => self.store.runtime_conversation(None, Some(&task)),
            None => Ok(None),
        }
    }

    fn adopt(&mut self) -> BTreeSet<String> {
        let mut failures = BTreeSet::new();
        let mut candidates = noted(&mut failures, checkout_directories(self.state));
        let mut projects: BTreeSet<String> =
            noted(&mut failures, self.store.conversation_projects())
                .into_iter()
                .collect();
        projects.extend(noted(&mut failures, self.store.recorded_projects()).into_keys());
        for project in projects {
            let Ok(repository) = self.repository(&project) else {
                continue;
            };
            candidates.extend(
                branch_checkout_names(&repository.branches)
                    .map(|name| name.strip_prefix("combine-").unwrap_or(name).to_owned()),
            );
        }
        candidates.extend(noted(&mut failures, self.views_with_retained_history()));
        let bases = noted(&mut failures, self.legacy_base_identities());
        for name in &candidates {
            noted(&mut failures, self.adopt_scratch(name, &bases));
        }
        for plan in noted(&mut failures, self.store.plan_ids()) {
            noted(&mut failures, self.adopt_plan_base(&plan));
        }
        noted(&mut failures, adopt_checkouts(self.store, candidates));
        self.adopt_sessions(&mut failures);
        failures
    }

    fn views_with_retained_history(&mut self) -> Result<Vec<String>> {
        let directory = worktree_directory(self.state)?;
        let mut names = Vec::new();
        for (project, cwd) in self.store.run_directories()? {
            if cwd.parent() != Some(directory.as_path()) || present(&cwd)? {
                continue;
            }
            let retained = self.project_repository(&project).is_ok_and(|repository| {
                repository
                    .histories
                    .contains_key(&git::view_snapshot_ref(&cwd))
            });
            if retained && let Some(name) = cwd.file_name().and_then(|name| name.to_str()) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    fn legacy_base_identities(&self) -> Result<BTreeMap<String, String>> {
        Ok(self
            .store
            .plan_spec_ids()?
            .iter()
            .map(|(plan, spec)| {
                (
                    legacy_base_name(plan, spec),
                    CheckoutIdentity::base(plan, spec),
                )
            })
            .collect())
    }

    fn adopt_scratch(&self, name: &str, bases: &BTreeMap<String, String>) -> Result<()> {
        let (identity, label) = if let Some(identity) = bases.get(name) {
            (identity.clone(), "base")
        } else if let Some(identity) = self.resume_identity(name)? {
            (identity, "resume")
        } else {
            return Ok(());
        };
        self.adopt_name(Namespace::Checkout, &identity, name, Some(label))
    }

    fn resume_identity(&self, name: &str) -> Result<Option<String>> {
        let Some((task, generation)) = name
            .strip_prefix("resume-")
            .and_then(|rest| rest.rsplit_once("-g"))
        else {
            return Ok(None);
        };
        let Ok(generation) = generation.parse() else {
            return Ok(None);
        };
        Ok(self
            .store
            .runtime_conversation(None, Some(task))?
            .map(|_| CheckoutIdentity::resume(task, generation)))
    }

    fn adopt_plan_base(&self, plan: &str) -> Result<()> {
        let legacy = hash(plan.as_bytes());
        if present(&self.state.join("plan-bases").join(&legacy))? {
            self.adopt_name(Namespace::Plan, plan, &legacy, None)?;
        }
        Ok(())
    }

    fn adopt_name(
        &self,
        namespace: Namespace,
        identity: &str,
        name: &str,
        label: Option<&str>,
    ) -> Result<()> {
        if self.store.runtime_name_owner(namespace, name)?.is_none() {
            runtime_names::register(self.store, namespace, identity, name, true, label)?;
        }
        Ok(())
    }

    fn records(&self, pending: &PendingName) -> Option<Records> {
        let (root, sources) = if pending.namespace == Namespace::Plan {
            let root = self.state.join("plan-bases");
            let source = root.join(&pending.name);
            (root, vec![source])
        } else {
            let Some(CheckoutIdentity::Task { task, .. }) =
                CheckoutIdentity::decode(&pending.identity)
            else {
                return None;
            };
            let root = self.state.join("task-state");
            let mut sources = vec![root.join(&pending.name)];
            if let Ok(id) = task_path_component(&task)
                && id != pending.name
            {
                sources.insert(0, root.join(id));
            }
            (root, sources)
        };
        Some(Records {
            sources,
            to: root.join(&pending.target),
        })
    }

    fn checkout(&mut self, pending: &PendingName) -> Result<Option<Checkout>> {
        if pending.namespace != Namespace::Checkout {
            return Ok(None);
        }
        let prefix = branch_prefix(&pending.identity)?;
        let conversation = self.owner(pending)?;
        let repository = self.owning_repository(conversation.as_deref())?;
        let directory = worktree_directory(self.state)?;
        let (from, old) = (
            directory.join(&pending.name),
            format!("{prefix}{}", pending.name),
        );
        let mut target = pending.target.clone();
        if repository.branches.contains(&old)
            && repository.branches.contains(&format!("{prefix}{target}"))
            && !present(&directory.join(&target))?
        {
            target = runtime_names::retarget(
                self.store,
                pending.namespace,
                &pending.identity,
                |name| {
                    Ok(repository.branches.contains(&format!("{prefix}{name}"))
                        || present(&directory.join(name))?)
                },
            )?;
        }
        Ok(Some(Checkout {
            from,
            to: directory.join(&target),
            old,
            new: format!("{prefix}{target}"),
            repository,
        }))
    }

    fn half_moved(&mut self, resource: &Resource) -> Result<bool> {
        let pending = match resource {
            Resource::Name(pending) => pending,
            Resource::Session(conversation) => return self.session_half_moved(conversation),
        };
        if let Some(records) = self.records(pending)
            && records.already_renamed()?
        {
            return Ok(true);
        }
        if pending.namespace != Namespace::Checkout {
            return Ok(false);
        }
        let directory = worktree_directory(self.state)?;
        if !present(&directory.join(&pending.name))? && present(&directory.join(&pending.target))? {
            return Ok(true);
        }
        let prefix = branch_prefix(&pending.identity)?;
        let conversation = self.owner(pending)?;
        let branches = &self.owning_repository(conversation.as_deref())?.branches;
        Ok(!branches.contains(&format!("{prefix}{}", pending.name))
            && branches.contains(&format!("{prefix}{}", pending.target)))
    }

    fn migrate(&mut self, pending: &PendingName) -> std::result::Result<(), Failure> {
        let checkout = self.checkout(pending)?;
        let mut pending = pending.clone();
        if let Some(target) = checkout
            .as_ref()
            .and_then(|checkout| checkout.to.file_name()?.to_str())
        {
            pending.target = target.to_owned();
        }
        let records = self.records(&pending);
        let found = checkout.as_ref().map(inspect).transpose()?;
        let mut done = earlier_steps(found.as_ref(), records.as_ref())?;
        let result = self.complete(
            &pending,
            checkout.as_ref().zip(found),
            records.as_ref(),
            &mut done,
        );
        match result {
            Err(Failure::Refused(error)) => {
                Err(take_back(done, checkout.as_ref(), records.as_ref(), error).into())
            }
            result => result,
        }
    }

    fn completed_step(&mut self) -> std::result::Result<(), Failure> {
        if let Some(left) = &mut self.steps_left {
            *left = left.saturating_sub(1);
            if *left == 0 {
                return Err(Failure::Interrupted);
            }
        }
        Ok(())
    }

    fn complete(
        &mut self,
        pending: &PendingName,
        checkout: Option<(&Checkout, Found)>,
        records: Option<&Records>,
        done: &mut Vec<Step>,
    ) -> std::result::Result<(), Failure> {
        let source = records.map(Records::source).transpose()?.flatten();
        if let Some((checkout, found)) = &checkout {
            if found.at_old {
                git::move_worktree(checkout.repository.root()?, &checkout.from, &checkout.to)?;
                done.push(Step::Worktree);
                self.completed_step()?;
            }
            if found.old_branch {
                git::rename_branch(checkout.repository.root()?, &checkout.old, &checkout.new)?;
                done.push(Step::Branch);
                self.completed_step()?;
            }
        }
        if let Some((source, records)) = source.zip(records) {
            fs::rename(source, &records.to)?;
            done.push(Step::Records(source.to_owned()));
            self.completed_step()?;
        }
        let checkout = checkout.map(|(checkout, _)| checkout);
        if let Some(checkout) = checkout
            && let Some(commit) = checkout
                .repository
                .histories
                .get(&git::view_snapshot_ref(&checkout.from))
        {
            git::keep_view_history(checkout.repository.root()?, &checkout.to, commit)?;
            self.completed_step()?;
        }
        self.commit(pending, checkout, records)?;
        self.completed_step()
    }

    fn commit(
        &self,
        pending: &PendingName,
        checkout: Option<&Checkout>,
        records: Option<&Records>,
    ) -> Result<()> {
        let mut paths = Vec::new();
        if let Some(checkout) = checkout {
            paths.push((checkout.from.clone(), checkout.to.clone()));
        }
        if let Some(records) = records
            && present(&records.to)?
        {
            paths.extend(
                records
                    .sources
                    .iter()
                    .map(|source| (source.clone(), records.to.clone())),
            );
        }
        self.store.commit_runtime_move(&RuntimeMove {
            renames: std::slice::from_ref(pending),
            former_and_current_paths: &paths,
            former_and_current_branch: checkout
                .map(|checkout| (checkout.old.as_str(), checkout.new.as_str())),
            repository: checkout.and_then(|checkout| checkout.repository.identity.as_deref()),
        })
    }

    fn remaining(&self, queue: &[(bool, Resource)]) -> Result<Vec<Report>> {
        let mut counts = BTreeMap::<Option<String>, usize>::new();
        for (_, resource) in queue {
            *counts.entry(self.conversation(resource)?).or_default() += 1;
        }
        Ok(counts
            .into_iter()
            .map(|(conversation, count)| Report {
                conversation,
                text: format!(
                    "{count} runtime resources remain to be renamed; they keep their names \
                     and the next start continues"
                ),
            })
            .collect())
    }
}

fn earlier_steps(found: Option<&Found>, records: Option<&Records>) -> Result<Vec<Step>> {
    let mut done = Vec::new();
    if let Some(found) = found {
        if found.at_new {
            done.push(Step::Worktree);
        }
        if found.new_branch {
            done.push(Step::Branch);
        }
    }
    if let Some(records) = records
        && records.already_renamed()?
        && let Some(source) = records.sources.first()
    {
        done.push(Step::Records(source.clone()));
    }
    Ok(done)
}

fn take_back(
    done: Vec<Step>,
    checkout: Option<&Checkout>,
    records: Option<&Records>,
    error: Error,
) -> Error {
    taken_back(done, error, |step| {
        let undone = match step {
            Step::Worktree => checkout.map(|checkout| {
                git::move_worktree(checkout.repository.root()?, &checkout.to, &checkout.from)
            }),
            Step::Branch => checkout.map(|checkout| {
                git::rename_branch(checkout.repository.root()?, &checkout.new, &checkout.old)
            }),
            Step::Records(source) => records.map(|records| {
                require(!present(&source)?, &occupied(&source))?;
                Ok(fs::rename(&records.to, &source)?)
            }),
        };
        undone.unwrap_or(Ok(()))
    })
}

fn taken_back<S>(done: Vec<S>, error: Error, mut undo: impl FnMut(S) -> Result<()>) -> Error {
    let mut message = error.to_string();
    for step in done.into_iter().rev() {
        if let Err(failed) = undo(step) {
            message = format!("{message}; it could not be moved back: {failed}");
        }
    }
    Error::Invalid(message)
}
