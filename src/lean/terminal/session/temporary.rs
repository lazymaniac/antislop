//! The directory for the temporary files of one agent.
//!
//! Agents try things out: they copy the project, build the copy and run it.
//! Such a copy can take many gigabytes, and nobody deletes it when the agent
//! leaves it in the shared temporary directory of the system. So every agent's
//! program gets a directory of its own as `TMPDIR`, the variable by which
//! programs find the place for temporary files, and the directory goes when the
//! program ends.
use super::super::*;
use std::path::{Path, PathBuf};

/// The variable by which a program finds the place for its temporary files.
pub(super) const VARIABLE: &str = "TMPDIR";

/// Deletes the directory with everything in it when dropped.
pub(in crate::lean::terminal) struct Temporary(PathBuf);

impl Temporary {
    pub(super) fn create(state: &Path) -> Result<Self> {
        let path = shared()?.join(format!("{}{}", prefix(state), &crate::id()[..8]));
        crate::lean::daemon::private_directory(&path)?;
        Ok(Self(path))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // Most agents leave nothing. A build takes seconds to delete, and the
        // caller may hold a lock that others wait for.
        if std::fs::remove_dir(&self.0).is_err() {
            delete(vec![std::mem::take(&mut self.0)]);
        }
    }
}

/// Deletes what agents of an earlier daemon left, for example after a crash.
/// No agent of this state may be running.
pub(in crate::lean) fn remove_leftovers(state: &Path) -> Result<()> {
    let prefix = prefix(&state.canonicalize()?);
    let is_left = |path: &PathBuf| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
    };
    // Listed before this daemon starts agents, so that theirs are not among them.
    let left: Vec<_> = std::fs::read_dir(shared()?)?
        .flatten()
        .map(|entry| entry.path())
        .filter(is_left)
        .collect();
    if !left.is_empty() {
        delete(left);
    }
    Ok(())
}

/// What cannot be deleted now is tried again when the daemon starts.
fn delete(directories: Vec<PathBuf>) {
    std::thread::spawn(move || {
        for directory in directories {
            let _ = std::fs::remove_dir_all(directory);
        }
    });
}

/// Begins the names of the directories that belong to one daemon.
fn prefix(state: &Path) -> String {
    let project = crate::hash(state.to_string_lossy().as_bytes());
    format!("agent-{}-", &project[..8])
}

/// The path is short, because a program that opens a socket in its temporary
/// directory may use about a hundred characters for the whole path.
pub(in crate::lean) fn shared() -> Result<PathBuf> {
    // SAFETY: geteuid has no arguments or failure modes.
    let user = unsafe { libc::geteuid() };
    let path = std::fs::canonicalize("/tmp")?.join(format!("antislop-{user}"));
    crate::lean::daemon::private_directory(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn core(directory: &Path) -> Arc<Core> {
        let config =
            crate::config::Config::from_toml(include_str!("../../../../examples/antislop.toml"))
                .unwrap();
        Core::open(&directory.join("state"), config).unwrap()
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_copy_an_agent_leaves_in_its_temporary_directory_goes_with_the_agent() {
        let directory = tempfile::tempdir().unwrap();
        let core = core(directory.path());
        let told = directory.path().join("told");
        let script = "mkdir -p \"$TMPDIR/copy/target\"; echo x > \"$TMPDIR/copy/target/big\"; \
                      printf %s \"$TMPDIR\" > \"$0.new\"; mv \"$0.new\" \"$0\"; sleep 60";
        let mut command = CommandBuilder::new("sh");
        command.args(["-c", script, told.to_str().unwrap()]);
        let mut session = Session::spawn(command, core.weak.get().unwrap(), "sh", 80, 24).unwrap();
        wait_until("the agent never started", || told.exists());
        let temporary = PathBuf::from(std::fs::read_to_string(&told).unwrap());
        assert!(temporary.join("copy/target/big").exists());
        assert!(temporary.as_os_str().len() < 60, "{}", temporary.display());

        session.terminate().unwrap();
        wait_until("the copy was left behind", || !temporary.exists());
    }

    #[test]
    fn the_start_deletes_what_a_crash_left_and_nothing_of_another_daemon() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("state");
        drop(core(directory.path()));
        let left = Temporary::create(&state.canonicalize().unwrap()).unwrap();
        let foreign = Temporary::create(&directory.path().join("other")).unwrap();
        for temporary in [&left, &foreign] {
            std::fs::write(temporary.path().join("file"), "x").unwrap();
        }

        let _core = core(directory.path());
        wait_until("the start kept it", || !left.path().exists());
        assert!(foreign.path().join("file").exists());
    }
}
