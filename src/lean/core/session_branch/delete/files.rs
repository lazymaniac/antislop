//! What a session owns on disk outside Git.
use super::*;
use crate::lean::core::task::runtime;
use std::ffi::{OsStr, OsString};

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
            let owns = |session: OsString| {
                let mut names = owned.iter().map(|path| path.file_name());
                names.any(|name| name == Some(session.as_os_str()))
            };
            if launched_session(&launch).is_some_and(owns) {
                remove_directory(&launch)?;
            }
        }
        owned.iter().try_for_each(|path| remove_file(path))
    }
}

/// The file name of the Pi session a launch directory was made for. A state
/// directory rename leaves the former path in `status.json`, so only the name,
/// a random UUID, still identifies the session.
fn launched_session(launch: &Path) -> Option<OsString> {
    let status = std::fs::read(launch.join("status.json")).ok()?;
    let status: serde_json::Value = serde_json::from_slice(&status).ok()?;
    let session = Path::new(status["session_file"].as_str()?);
    session.file_name().map(OsStr::to_owned)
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
    git::entries_ok(project, &["worktree", "remove", "--force", &target]).map(drop)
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
