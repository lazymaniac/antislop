//! Project checks the runtime runs itself on a worker's committed result.
//! A failure goes back to the worker before any review; a passing result is
//! kept by Git tree and command, so the same tree is never checked twice.
use crate::lean::process_tree::{self, MARKER};
use crate::lean::*;
use rusqlite::OptionalExtension;
use std::fs;
use std::os::unix::process::CommandExt;
use std::time::Duration;

const TAIL: usize = 4000;

/// One command on one tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct Check {
    pub command: String,
    /// `None` when a signal ended the command.
    pub exit: Option<i32>,
    pub log: PathBuf,
    /// Log of the same failure on the task's base, which the task did not cause.
    pub base_failure: Option<PathBuf>,
}

impl Check {
    pub(in crate::lean::core) fn passed(&self) -> bool {
        self.exit == Some(0)
    }

    pub(in crate::lean::core) fn status(&self) -> String {
        self.exit
            .map_or_else(|| "signal".into(), |exit| format!("exit {exit}"))
    }
}

/// What the runtime is doing with a result, for the user to see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean) enum Step<'a> {
    /// The checks of another task run first.
    Waiting,
    Running {
        command: &'a str,
        position: usize,
        total: usize,
        /// The command failed and now runs on the code before the task.
        at_base: bool,
        /// Receives the output while the command runs.
        log: &'a Path,
    },
    Finished,
}

impl Step<'_> {
    pub(in crate::lean) fn payload(&self, id: &str, task: &str) -> serde_json::Value {
        match self {
            Self::Waiting => json!({"id": id, "task": task, "state": "waiting"}),
            Self::Running {
                command,
                position,
                total,
                at_base,
                log,
            } => json!({"id": id, "task": task, "state": "running", "command": command,
                "position": position, "total": total, "at_base": at_base, "log": log}),
            Self::Finished => json!({"id": id, "task": task, "state": "finished"}),
        }
    }
}

/// The commit to check and where it is checked out.
#[derive(Clone, Copy)]
pub(in crate::lean) struct Subject<'a> {
    pub project: &'a Path,
    pub worktree: &'a Path,
    pub base: &'a str,
    pub result: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) struct Report {
    pub tree: String,
    pub checks: Vec<Check>,
}

impl Report {
    /// Failures the worker's own change caused.
    pub(in crate::lean) fn failures(&self) -> impl Iterator<Item = &Check> {
        self.checks
            .iter()
            .filter(|check| !check.passed() && check.base_failure.is_none())
    }

    pub(in crate::lean) fn for_worker(&self) -> String {
        let failures = self
            .failures()
            .map(|check| {
                let tail = tail(&check.log).unwrap_or_else(|error| error.to_string());
                format!(
                    prompts::template!(VERIFICATION_FAILURE),
                    command = check.command,
                    status = check.status(),
                    log = check.log.display(),
                    tail = crate::lean::prompt_context::untrusted(
                        prompts::VERIFICATION_OUTPUT_LABEL,
                        &tail
                    )
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            prompts::template!(VERIFICATION_FOLLOWUP),
            failures = failures
        )
    }

    pub(in crate::lean) fn for_reviewer(&self) -> String {
        let checks = self
            .checks
            .iter()
            .map(|check| {
                format!(
                    prompts::template!(VERIFICATION_RESULT),
                    command = check.command,
                    status = check.status(),
                    base = check
                        .base_failure
                        .as_ref()
                        .map(|log| format!(
                            prompts::template!(VERIFICATION_FAILS_AT_BASE),
                            log = log.display()
                        ))
                        .unwrap_or_default(),
                    log = check.log.display()
                )
            })
            .collect::<String>();
        format!(
            prompts::template!(VERIFICATION_REVIEW),
            tree = self.tree,
            checks = checks
        )
    }
}

/// What the worker should know about the checks before it starts.
pub(in crate::lean) fn announced_checks(commands: &[String]) -> String {
    if commands.is_empty() {
        return String::new();
    }
    let list = commands
        .iter()
        .map(|command| format!("- `{command}`\n"))
        .collect::<String>();
    format!(prompts::template!(VERIFICATION_NOTICE), commands = list)
}

impl Core {
    /// Runs the configured checks on a committed result and tells `observe`
    /// about every step. `None` means the task was cancelled meanwhile.
    pub(in crate::lean) fn verify_result(
        &self,
        commands: &[String],
        subject: Subject<'_>,
        cancel: &AtomicBool,
        observe: &dyn Fn(Step<'_>),
    ) -> Result<Option<Report>> {
        observe(Step::Waiting);
        let report = self.run_checks(commands, subject, cancel, observe);
        observe(Step::Finished);
        report
    }

    fn run_checks(
        &self,
        commands: &[String],
        subject: Subject<'_>,
        cancel: &AtomicBool,
        observe: &dyn Fn(Step<'_>),
    ) -> Result<Option<Report>> {
        let Subject {
            project,
            worktree,
            base,
            result,
        } = subject;
        // Checks load the whole machine; two at once only slow each other and
        // disturb timing-sensitive tests.
        let Some(_running) = mail::lock_cancellable(&self.locks.verifying, cancel) else {
            return Ok(None);
        };
        let tree = git::tree_identity(worktree, result)?;
        let base_tree = git::tree_identity(worktree, base)?;
        let mut checks = Vec::new();
        for (index, command) in commands.iter().enumerate() {
            let announce = |at_base, tree: &str| {
                observe(Step::Running {
                    command,
                    position: index + 1,
                    total: commands.len(),
                    at_base,
                    log: &self.check_log(tree, command),
                });
            };
            let mut check = match self.recorded_check(&tree, command)? {
                Some(check) if check.passed() => check,
                _ => {
                    announce(false, &tree);
                    match self.run_check(&tree, command, worktree, cancel)? {
                        Some(check) => check,
                        None => return Ok(None),
                    }
                }
            };
            if !check.passed() {
                let at_base = match self.recorded_check(&base_tree, command)? {
                    Some(check) => check,
                    None => {
                        announce(true, &base_tree);
                        let checkout = self.baseline_checkout(project, base)?;
                        match self.run_check(&base_tree, command, &checkout, cancel)? {
                            Some(check) => check,
                            None => return Ok(None),
                        }
                    }
                };
                check.base_failure = (!at_base.passed()).then_some(at_base.log);
            }
            checks.push(check);
        }
        Ok(Some(Report { tree, checks }))
    }

    pub(in crate::lean::core) fn baseline_path(&self) -> PathBuf {
        self.state.join("verification").join("baseline")
    }

    /// One checkout serves every baseline, so its build output is reused.
    pub(in crate::lean::core) fn baseline_checkout(
        &self,
        project: &Path,
        base: &str,
    ) -> Result<PathBuf> {
        let path = self.baseline_path();
        if path.exists() && same_repository(&path, project) {
            git::reset_to_commit(&path, base)?;
            return Ok(path);
        }
        // Left by a review of another private repository.
        if path.exists() {
            fs::remove_dir_all(&path)?;
        }
        fs::create_dir_all(self.state.join("verification"))?;
        git::add_detached(project, &path, base)?;
        Ok(path)
    }

    pub(in crate::lean::core) fn recorded_check(
        &self,
        tree: &str,
        command: &str,
    ) -> Result<Option<Check>> {
        Ok(self
            .store
            .db()
            .query_row(
                "SELECT exit,log FROM verification_checks WHERE tree=?1 AND command=?2",
                [tree, command],
                |row| {
                    Ok(Check {
                        command: command.into(),
                        exit: row.get(0)?,
                        log: PathBuf::from(row.get::<_, String>(1)?),
                        base_failure: None,
                    })
                },
            )
            .optional()?)
    }

    fn check_log(&self, tree: &str, command: &str) -> PathBuf {
        let name = format!("{}.log", &crate::hash(command.as_bytes())[..16]);
        self.state
            .join("verification")
            .join("logs")
            .join(tree)
            .join(name)
    }

    pub(in crate::lean::core) fn run_check(
        &self,
        tree: &str,
        command: &str,
        cwd: &Path,
        cancel: &AtomicBool,
    ) -> Result<Option<Check>> {
        let log = self.check_log(tree, command);
        std::fs::create_dir_all(log.parent().expect("a log has a directory"))?;
        let output = std::fs::File::create(&log)?;
        let marker = process_tree::marker(&self.state);
        let mut child = std::process::Command::new("sh")
            .args(["-c", command])
            .current_dir(cwd)
            .env(MARKER, &marker)
            .stdin(std::process::Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output)
            .process_group(0)
            .spawn()?;
        let pid = child.id() as i32;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if cancel.load(Ordering::SeqCst) => {
                    process_tree::kill_descendants(Some(pid), &marker);
                    // SAFETY: the unreaped child owns the group made at spawn.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                    break child.wait();
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => break Err(error),
            }
        }?;
        // A finished command must not leave background work in the checkout.
        process_tree::kill_descendants(None, &marker);
        if cancel.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let check = Check {
            command: command.into(),
            exit: status.code(),
            log,
            base_failure: None,
        };
        self.store.db().execute(
            "INSERT OR REPLACE INTO verification_checks(tree,command,exit,log,finished_ms) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![tree, command, check.exit, check.log.to_string_lossy(), store::now_ms()],
        )?;
        Ok(Some(check))
    }
}

/// Whether the checkout at `path` is a worktree of the repository `project`.
fn same_repository(path: &Path, project: &Path) -> bool {
    let identity = |dir| paths::project_identity(dir).ok();
    identity(path) == identity(project)
}

fn tail(path: &Path) -> Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(4 * TAIL as u64)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(agent::clip_tail(&String::from_utf8_lossy(&bytes), TAIL))
}

#[cfg(test)]
#[path = "verification/tests.rs"]
mod tests;
