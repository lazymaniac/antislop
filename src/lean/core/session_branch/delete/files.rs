//! What a session owns on disk outside Git.
use super::*;
use crate::lean::core::task::runtime;

impl Resources {
    /// Removes the working files of tasks, plan bases, Pi sessions and the
    /// session's branch record.
    pub(super) fn remove_files(&self, core: &Core) -> Result<()> {
        for task in &self.tasks {
            if let Some(files) = runtime::owner_directory(&core.store, &core.state, task)? {
                remove_directory(&files)?;
            }
        }
        for plan in &self.plans {
            remove_file(&core.plan_base_path(plan)?)?;
        }
        self.remove_pi_sessions(core)?;
        remove_file(&core.session_branch_path(&self.conversation)?)
    }

    /// Pi keeps its sessions in the state directory; other CLIs keep their own.
    fn remove_pi_sessions(&self, core: &Core) -> Result<()> {
        let runtime = core.state.join("pi");
        let sessions = runtime.join("sessions");
        let owned: Vec<PathBuf> = core
            .store
            .provider_sessions(&self.conversation)?
            .into_iter()
            .map(PathBuf::from)
            .filter(|path| path.parent() == Some(&sessions))
            .collect();
        if owned.is_empty() {
            return Ok(());
        }
        for name in entry_names(&runtime)? {
            let launch = runtime.join(name);
            if launched_session(&launch).is_some_and(|session| owned.contains(&session)) {
                remove_directory(&launch)?;
            }
        }
        owned.iter().try_for_each(|path| remove_file(path))
    }
}

/// The Pi session a launch directory was made for.
fn launched_session(launch: &Path) -> Option<PathBuf> {
    let status = std::fs::read(launch.join("status.json")).ok()?;
    let status: serde_json::Value = serde_json::from_slice(&status).ok()?;
    status["session_file"].as_str().map(PathBuf::from)
}

/// Removes a checkout the runtime allocated at `path`, also one whose earlier
/// removal was cut short.
pub(super) fn remove_checkout(project: Option<&Path>, path: &Path) -> Result<()> {
    let linked = path.join(".git").is_file();
    let (Some(project), true) = (project, linked) else {
        return remove_directory(path);
    };
    require_no_symlink(path)?;
    require(
        git::worktree_project(path)?.canonicalize()?
            == git::worktree_project(project)?.canonicalize()?,
        &format!(
            "{} belongs to another repository; preserved",
            path.display()
        ),
    )?;
    let target = path.to_string_lossy();
    git::ok(project, &["worktree", "remove", "--force", &target]).map(drop)
}

fn remove_directory(path: &Path) -> Result<()> {
    require_no_symlink(path)?;
    ignore_missing(std::fs::remove_dir_all(path))
}

fn remove_file(path: &Path) -> Result<()> {
    ignore_missing(std::fs::remove_file(path))
}

fn require_no_symlink(path: &Path) -> Result<()> {
    require(
        !path.is_symlink(),
        &format!("{} is a symlink; preserved", path.display()),
    )
}

fn ignore_missing(result: std::io::Result<()>) -> Result<()> {
    match result {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
