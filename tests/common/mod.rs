//! Helpers shared by the integration tests.
#![allow(dead_code)]

use antislop::config::{CommandTime, Config, OwnCheck, ProjectCommand, WorkKind};
use antislop::lean::{Core, Startup, risks, tasks};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
#[path = "../support/resources.rs"]
mod resources;
pub mod tui;
#[allow(unused_imports)]
pub use resources::{
    ChildGuard, TestDir, cleanup_failure, daemon_lock_released, daemon_lock_released_file,
    git_output, retain_resources, tempdir,
};

#[track_caller]
pub fn wait_until(what: &str, done: impl FnMut() -> bool) {
    resources::wait_for(what, 20, done);
}

#[track_caller]
pub fn wait_until_or(done: impl FnMut() -> bool, failure: impl Fn() -> String) {
    resources::wait_for_or(20, done, failure);
}

/// Retries work refused while the finished session removes its checkouts.
#[track_caller]
pub fn after_cleanup<T>(work: impl FnMut() -> antislop::Result<T>) -> T {
    retry_while("finalizing its result", work)
}

/// Opens a state that this test held until now. Another thread may still be
/// closing the old core, which takes long on a busy machine.
#[track_caller]
pub fn reopen(state: &Path, config: &Config, startup: Startup) -> Arc<Core> {
    retry_while("another antislop process", || {
        Core::open_with(state, config.clone(), startup)
    })
}

#[track_caller]
fn retry_while<T>(refusal: &str, mut work: impl FnMut() -> antislop::Result<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match work() {
            Err(error) if error.to_string().contains(refusal) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result.unwrap(),
        }
    }
}

pub struct ReleaseOnDrop(pub std::path::PathBuf);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        if let Err(error) = std::fs::write(&self.0, "release") {
            resources::cleanup_failure(format!("release barrier {}: {error}", self.0.display()));
        }
    }
}

/// A command of the project that holds a real review: it writes its process
/// id to `started` in `directory` and waits until `release` exists there. It
/// also ends once the directory is gone, so that a failed test leaves nothing.
pub fn held_command(directory: &Path) -> String {
    let started = directory.join("started");
    let release = directory.join("release");
    format!(
        "echo $$ > '{}'; while [ -d '{}' ] && [ ! -e '{}' ]; do sleep 0.05; done",
        started.display(),
        directory.display(),
        release.display()
    )
}

/// Resolve relative states against the child's cwd and reject socket fallback.
pub fn assert_test_socket(state: &Path, process_cwd: &Path) {
    let resolved = if state.is_absolute() {
        state.to_path_buf()
    } else {
        process_cwd.canonicalize().unwrap().join(state)
    };
    let socket = antislop::lean::daemon::socket(state);
    assert_eq!(socket, state.join("core.sock"));
    assert!(
        resolved.as_os_str().len() + "/core.sock".len() < 100,
        "test socket too long: {resolved:?}"
    );
    let parent = resolved.parent().unwrap().canonicalize().unwrap();
    let parent = resources::external(&parent);
    let root = std::env::var_os("ANTISLOP_TEST_ROOT").expect("run ./cargo.sh test");
    let root = resources::external(Path::new(&root));
    assert!(
        parent.starts_with(root),
        "test socket must be owned by test root: {resolved:?}"
    );
}

/// A fixture daemon and the client that stops it before its directory is dropped.
pub struct Daemon {
    child: ChildGuard,
    pub client: antislop::lean::daemon::Client,
}

pub fn daemon_command(
    project: &Path,
    config: &Path,
    state: &Path,
    registry: Option<&Path>,
) -> std::process::Command {
    use std::process::{Command, Stdio};
    runtime_environment(project);
    assert_test_socket(state, Path::new("."));
    antislop::lean::daemon::private_directory(state).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_antislop"));
    command
        .arg("__core")
        .arg(project)
        .arg(config)
        .arg(state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if let Some(registry) = registry {
        command.env("ANTISLOP_CONFIG_DIR", registry);
    }
    command
}

impl Daemon {
    pub fn start(project: &Path, config: &Path, state: &Path, registry: Option<&Path>) -> Self {
        Self::launch(
            daemon_command(project, config, state, registry),
            state,
            None,
        )
    }

    pub fn launch(
        mut command: std::process::Command,
        state: &Path,
        stderr_log: Option<&Path>,
    ) -> Self {
        use antislop::lean::daemon::Client;
        if let Some(path) = stderr_log {
            command.stderr(std::fs::File::create(path).unwrap());
        }
        let mut child = ChildGuard::new(command.spawn().expect("start isolated test daemon"));
        let client = Client::at(state);
        wait_for_daemon(&mut child, &client, stderr_log);
        Self { child, client }
    }
}

pub fn wait_for_daemon(
    child: &mut ChildGuard,
    client: &antislop::lean::daemon::Client,
    stderr_log: Option<&Path>,
) {
    use antislop::lean::daemon::{ControlRequest, Request};
    let stderr = || {
        stderr_log
            .map(|path| {
                format!(
                    "{}: {}",
                    path.display(),
                    std::fs::read_to_string(path).unwrap_or_default()
                )
            })
            .unwrap_or_default()
    };
    wait_until_or(
        || {
            if let Some(status) = child.try_wait().unwrap() {
                panic!(
                    "fixture daemon exited during startup ({status}): {}",
                    stderr()
                );
            }
            client
                .call(&Request::Control(ControlRequest::Identity))
                .is_ok()
        },
        || {
            format!(
                "timed out waiting for fixture daemon identity: {}",
                stderr()
            )
        },
    );
}

impl Drop for Daemon {
    fn drop(&mut self) {
        stop_daemon(&self.client);
        self.child.stop();
    }
}

/// Own an autostarted daemon's state for the whole consumer scope.
/// Declare before starting the frontend, after allocating the fixture directory.
pub struct DaemonStateGuard(pub std::path::PathBuf);

impl Drop for DaemonStateGuard {
    fn drop(&mut self) {
        stop_daemon(&antislop::lean::daemon::Client::at(&self.0));
    }
}

pub fn stop_daemon(client: &antislop::lean::daemon::Client) {
    stop_daemon_within(client, Duration::from_secs(120));
}

/// `release` bounds the wait for the state lock after the stop.
pub fn stop_daemon_within(client: &antislop::lean::daemon::Client, release: Duration) {
    use std::os::unix::fs::FileTypeExt;
    let stopped = antislop::lean::daemon::Client::stop(client.state_dir(), true);
    // A process forked just before the stop can hold a copy of the lock for a
    // moment longer.
    let deadline = Instant::now() + release;
    let released = loop {
        match resources::daemon_lock_released(client.state_dir()) {
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            released => break released,
        }
    };
    if let Err(error) = stopped.map(|_| ()).map_err(|e| e.to_string()).and(released) {
        let message = format!(
            "stop owned daemon {}: {error}",
            client.state_dir().display()
        );
        resources::retain_resources(client.state_dir(), &message);
        resources::cleanup_failure(message);
        return;
    }
    // State ownership includes exactly its endpoint, including the long-path fallback.
    let socket = antislop::lean::daemon::socket(client.state_dir());
    match std::fs::symlink_metadata(&socket) {
        Ok(metadata) if metadata.file_type().is_socket() => {
            if let Err(error) = std::fs::remove_file(&socket) {
                resources::cleanup_failure(format!(
                    "remove owned socket {}: {error}",
                    socket.display()
                ));
            }
        }
        Ok(_) => resources::cleanup_failure(format!(
            "owned socket path is no longer a socket: {}",
            socket.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => resources::cleanup_failure(format!(
            "inspect owned socket {}: {error}",
            socket.display()
        )),
    }
}

/// Creates the local `main` ref required before a session branch can start.
pub fn initialize_git_project(project: &Path) {
    git_output(project, &["init", "--quiet", "--initial-branch=main"]);
    git_output(
        project,
        &[
            "-c",
            "user.name=Antislop Test",
            "-c",
            "user.email=antislop-test@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initialize test project",
        ],
    );
}

/// Validate pre-launch isolation; never mutate environment in a threaded test.
pub fn runtime_environment(_project: &Path) {
    let root = std::env::var_os("ANTISLOP_TEST_ROOT").expect("run ./cargo.sh test");
    let root = resources::external(Path::new(&root));
    for name in ["ANTISLOP_CONFIG_DIR", "ANTISLOP_STATE_ROOT"] {
        let path = std::env::var_os(name).unwrap_or_else(|| {
            panic!("{name} missing; run ./cargo.sh test (tests/support/README.md)")
        });
        let path = resources::external(Path::new(&path));
        assert!(
            path.starts_with(&root),
            "{name} must be owned by test root: {path:?}"
        );
    }
}

pub fn install_probe_cli(path: &Path, source: &str) {
    resources::external(path.parent().unwrap());
    use std::os::unix::fs::PermissionsExt;
    // Reuse the canonical protocol without loading support/mod.rs twice in
    // integration crates that already declare their own support module.
    let source = source.replacen(
        "prompt = sys.argv[-1]",
        &format!(
            "prompt = sys.argv[-1]\n{}",
            include_str!("../support/task_cli.py")
        ),
        1,
    );
    std::fs::write(path, source).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    interactive(path);
}

/// Commands that every change of code has to pass.
pub fn run_commands(config: &mut Config, commands: &[&str]) {
    let named = commands.iter().enumerate().map(|(at, command)| {
        let run = (*command).to_owned();
        let when = CommandTime::EveryTask;
        let command = ProjectCommand {
            run,
            enabled: true,
            when,
        };
        (at.to_string(), command)
    });
    config.commands = named.collect();
}

/// Lets the work of `kind` be reviewed for `own` checks, each with its id, its
/// problem and how to find it, and for no shipped ones but `kept`.
pub fn review_only_for(config: &mut Config, kind: WorkKind, own: &[[&str; 3]], kept: &[&str]) {
    let shipped = risks::default_for_kind(kind).into_iter().map(|(id, _)| id);
    let off = shipped.filter(|id| !kept.contains(&id.as_str()));
    let off = off.map(|id| (id, false));
    let own_ones = own.iter().map(|[id, ..]| ((*id).to_owned(), true));
    let group = tasks::work_kind_name(kind).to_owned();
    config.checks.insert(group, off.chain(own_ones).collect());
    config
        .own_checks
        .extend(own.iter().map(|[id, problem, detect]| {
            let check = OwnCheck {
                problem: (*problem).to_owned(),
                detect: (*detect).to_owned(),
            };
            ((*id).to_owned(), check)
        }));
}

/// Settings with every route for integration tests that supply a fake `codex`
/// CLI for orchestration and planning, and an optional fake `agy` CLI for
/// workers and reviewers.
pub fn fixture_config_toml(codex: &Path, agy: Option<&Path>) -> String {
    let mut text = include_str!("../fixtures/every-route.toml").replace(
        "command = [\"codex\"]",
        &format!("command = [{:?}]", codex.to_string_lossy()),
    );
    if let Some(agy) = agy {
        text = text.replace(
            "command = [\"agy\"]",
            &format!("command = [{:?}]", agy.to_string_lossy()),
        );
        text.push_str("\n[profiles.orchestrator]\nprovider = \"codex\"\neffort = \"high\"\n");
        text = text
            .replace(
                "[orchestrator]\nprofile = \"agent\"",
                "[orchestrator]\nprofile = \"orchestrator\"",
            )
            .replace(
                "[routing.planning]\nexecutor = \"agent\"",
                "[routing.planning]\nexecutor = \"orchestrator\"",
            )
            .replace(
                "[routing.orchestration]\nexecutor = \"agent\"",
                "[routing.orchestration]\nexecutor = \"orchestrator\"",
            );
    } else {
        text = text.replace("provider = \"agy\"", "provider = \"codex\"");
    }
    text
}

include!("../support/fixture_cli.rs");
