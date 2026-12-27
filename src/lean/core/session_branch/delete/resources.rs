//! What a session owns in Git: checkouts, branches and history references.
use super::*;
use crate::lean::core::worktree::cleanup::allocations::{Allocation, allocations};

pub(super) struct Resources {
    pub conversation: String,
    /// The repository, when the project still is one.
    project: Option<PathBuf>,
    pub tasks: Vec<Task>,
    pub plans: Vec<String>,
    record: Option<SessionBranch>,
    allocations: Vec<Allocation>,
    /// The session's own checkouts: its result and its merge into main.
    checkouts: [PathBuf; 2],
}

impl Resources {
    pub(super) fn load(core: &Core, conversation: &str) -> Result<Self> {
        let project = PathBuf::from(core.store.conversation(conversation)?.project);
        let project = git::is_repository(&project).then_some(project);
        let tasks = core.store.tasks_of_conversation(Some(conversation))?;
        let record = if core.session_branch_path(conversation).try_exists()? {
            Some(core.load_session_branch(conversation)?)
        } else {
            None
        };
        Ok(Self {
            allocations: allocations(&core.state, project.as_deref(), &tasks)?,
            plans: core.store.plans_of_conversation(conversation)?,
            checkouts: [
                core.session_worktree_path(conversation),
                core.session_merge_path(conversation),
            ],
            conversation: conversation.to_owned(),
            project,
            tasks,
            record,
        })
    }

    /// Work that would be lost: uncommitted files, and commits of tasks that
    /// did not reach the session's result.
    pub(super) fn unsaved(&self) -> Result<Vec<String>> {
        let Some(project) = &self.project else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for path in self.paths().filter(|path| path.join(".git").is_file()) {
            let files = git::uncommitted(path)?;
            if !files.is_empty() {
                found.push(format!(
                    "{} uncommitted files in {}",
                    files.len(),
                    path.display()
                ));
            }
        }
        for allocation in &self.allocations {
            let unfinished = allocation
                .task
                .is_some_and(|task| !landed(&self.tasks[task]));
            if unfinished && self.has_own_commits(project, &allocation.branch)? {
                found.push(format!("unfinished work on branch {}", allocation.branch));
            }
        }
        Ok(found)
    }

    fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.allocations
            .iter()
            .map(|allocation| &allocation.path)
            .chain(&self.checkouts)
    }

    fn has_own_commits(&self, project: &Path, branch: &str) -> Result<bool> {
        if !branch_exists(project, branch)? {
            return Ok(false);
        }
        let result = self.record.as_ref().map(|record| record.branch.as_str());
        let mut arguments = vec!["rev-list".into(), "--count".into(), reference(branch)];
        for known in ["main"].into_iter().chain(result) {
            if branch_exists(project, known)? {
                arguments.push(format!("^{}", reference(known)));
            }
        }
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        Ok(git::ok(project, &arguments)? != "0")
    }

    /// Removes every checkout, task branch and history reference. The result
    /// branch goes only when `main` contains it.
    pub(super) fn release_git(&self, core: &Core) -> Result<Option<String>> {
        for path in self.paths() {
            let _lease = core.try_lease_worktree(path).ok_or_else(|| {
                Error::Invalid(format!("{} is still in use; try again", path.display()))
            })?;
            files::remove_checkout(self.project.as_deref(), path)?;
        }
        let Some(project) = &self.project else {
            return Ok(None);
        };
        git::prune_worktrees(project)?;
        for allocation in &self.allocations {
            if branch_exists(project, &allocation.branch)? {
                git::delete_branch(project, &allocation.branch)?;
            }
        }
        self.remove_history(project)?;
        self.release_result(project)
    }

    fn remove_history(&self, project: &Path) -> Result<()> {
        let session = format!(
            "refs/antislop/session-history/{}/",
            crate::hash(self.conversation.as_bytes())
        );
        let mut references: Vec<String> = self
            .paths()
            .map(|path| {
                let name = crate::hash(path.as_os_str().as_encoded_bytes());
                format!("refs/antislop/view-history/{name}")
            })
            .collect();
        let listed = git::ok(project, &["for-each-ref", "--format=%(refname)", &session])?;
        references.extend(listed.lines().map(str::to_owned));
        for reference in references {
            // Deleting a reference that does not exist succeeds.
            git::ok(project, &["update-ref", "-d", &reference])?;
        }
        Ok(())
    }

    fn release_result(&self, project: &Path) -> Result<Option<String>> {
        let Some(record) = &self.record else {
            return Ok(None);
        };
        let branch = record.branch.clone();
        if !branch_exists(project, &branch)? {
            return Ok(None);
        }
        let merged = branch_exists(project, "main")?
            && git::git(
                project,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &reference(&branch),
                    "refs/heads/main",
                ],
            )?
            .status
            .success();
        let deleted = merged && remove_unless_refused(project, &branch)?;
        Ok((!deleted).then_some(branch))
    }
}

/// Whether Git removed `branch`. It refuses one the user has checked out; a
/// cancelled wait is no refusal.
fn remove_unless_refused(project: &Path, branch: &str) -> Result<bool> {
    match git::delete_branch(project, branch) {
        Err(Error::Cancelled) => Err(Error::Cancelled),
        removal => Ok(removal.is_ok()),
    }
}

/// Whether the session's result has everything this task made, or a revision
/// replaced the task.
fn landed(task: &Task) -> bool {
    use tasks::Outcome::{Applied, Committed, NoChanges, NotApplicable};
    let outcome = task
        .feedback
        .as_ref()
        .and_then(|feedback| feedback["integration"]["outcome"].as_str());
    let delivered = [Applied, Committed, NoChanges, NotApplicable]
        .iter()
        .any(|landed| outcome == Some(landed.name()));
    task.status == status::REVISED || task.status == status::APPROVED && delivered
}

fn reference(branch: &str) -> String {
    format!("refs/heads/{branch}")
}
