use super::{Foreground, Keyboard};
use crate::common;
use antislop::{
    config::Config,
    lean::{
        Core,
        content::Content,
        daemon::{Client, private_directory, socket},
        store::Store,
    },
};
use portable_pty::CommandBuilder;
use rusqlite::{Connection, OpenFlags};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub(super) const BIN: &str = env!("CARGO_BIN_EXE_antislop");
pub(super) const CONFIG: &str = include_str!("../../fixtures/one-profile.toml");

#[derive(Clone, Debug)]
pub struct FixtureOptions {
    pub git: bool,
    pub custom_config_toml: Option<String>,
}

impl Default for FixtureOptions {
    fn default() -> Self {
        Self {
            git: true,
            custom_config_toml: None,
        }
    }
}

impl FixtureOptions {
    pub fn codex_only() -> Self {
        Self {
            custom_config_toml: Some(CONFIG.replace("provider = \"agy\"", "provider = \"codex\"")),
            ..Self::default()
        }
    }
}

pub struct Fixture {
    daemon: Option<common::ChildGuard>,
    client: Client,
    pub conversation: String,
    pub project: PathBuf,
    pub state: PathBuf,
    directory: common::TestDir,
    launches: usize,
}

impl Fixture {
    /// Seed only the initial condition, before the daemon opens the database.
    pub fn new(seed: impl FnOnce(&Store, &str)) -> Self {
        Self::with_options(FixtureOptions::default(), |_, _| {}, seed)
    }

    pub fn with_config(config: impl Into<String>) -> Self {
        Self::with_options(
            FixtureOptions {
                custom_config_toml: Some(config.into()),
                ..FixtureOptions::default()
            },
            |_, _| {},
            |_, _| {},
        )
    }

    /// Customize the owned fixture root and project before seeding and launch.
    pub fn configured(setup: impl FnOnce(&Path, &Path), seed: impl FnOnce(&Store, &str)) -> Self {
        Self::with_options(FixtureOptions::default(), setup, seed)
    }

    /// Configure workspace options (Git initialization, other settings)
    /// and customize the owned fixture root/project before seeding and launch.
    pub fn with_options(
        options: FixtureOptions,
        setup: impl FnOnce(&Path, &Path),
        seed: impl FnOnce(&Store, &str),
    ) -> Self {
        let directory = common::tempdir();
        let root = directory.path();
        let project = root.join("p");
        let state = root.join("s");
        for path in [
            &project,
            &state,
            &root.join("c"),
            &root.join("r"),
            &root.join("home"),
        ] {
            private_directory(path).unwrap();
        }
        common::runtime_environment(&project);
        common::assert_test_socket(&state, &project);
        if options.git {
            common::initialize_git_project(&project);
        }
        install_provider(root);
        let base_config = options
            .custom_config_toml
            .unwrap_or_else(|| CONFIG.to_owned());
        let config = base_config
            .replace(
                "command = [\"codex\"]",
                &format!("command = [{:?}]", root.join("codex")),
            )
            .replace(
                "command = [\"agy\"]",
                &format!("command = [{:?}]", root.join("codex")),
            );
        let config_path = root.join("c/settings.toml");
        std::fs::write(&config_path, config).unwrap();
        setup(root, &project);
        let core = Core::open(&state, Config::load(&config_path).unwrap()).unwrap();
        let conversation = if options.git {
            core.start(&project).unwrap().id
        } else {
            let canonical = project.canonicalize().unwrap();
            core.store
                .create_conversation(&canonical.to_string_lossy())
                .unwrap()
                .id
        };
        seed(&core.store, &conversation);
        drop(core);

        let client = Client::at(&state);
        let mut fixture = Self {
            daemon: None,
            client,
            conversation,
            project,
            state,
            directory,
            launches: 0,
        };
        fixture.start_daemon();
        fixture
    }

    /// Cleanly stop the current daemon and start a fresh one on the same SQLite state.
    pub fn restart_daemon(&mut self) {
        self.stop();
        self.start_daemon();
    }

    /// Ends the daemon without a stop, as a crash does, and starts a fresh one.
    /// What ran is left as it was.
    pub fn crash_daemon(&mut self) {
        self.daemon.take().expect("the fixture daemon runs").stop();
        self.start_daemon();
    }

    /// Client connected to this fixture's owned daemon.
    /// The settings of all projects.
    pub fn settings(&self) -> PathBuf {
        self.directory.path().join("c/settings.toml")
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn start_daemon(&mut self) {
        let env = self.environment();
        start_daemon(
            &mut self.daemon,
            &self.client,
            &self.project,
            env,
            &self.directory.path().join("daemon.log"),
        );
    }

    pub fn foreground(&mut self, cols: u16, rows: u16, keyboard: Keyboard) -> Foreground {
        self.foreground_with(cols, rows, keyboard, |_| {})
    }

    /// Set per-launch terminal options without changing the test process environment.
    pub fn foreground_with(
        &mut self,
        cols: u16,
        rows: u16,
        keyboard: Keyboard,
        options: impl FnOnce(&mut CommandBuilder),
    ) -> Foreground {
        let mut command = chat_command(
            &self.project,
            &self.state,
            &self.conversation,
            self.environment(),
        );
        options(&mut command);
        self.launches += 1;
        let log = self
            .directory
            .path()
            .join(format!("foreground-{}.log", self.launches));
        Foreground::spawn(command, cols, rows, keyboard, log)
    }

    /// `antislop chat` on a pipe, which sends `message` and then prints what
    /// happens instead of drawing it.
    pub fn piped_chat(&self, message: &str) -> Command {
        let mut command = Command::new(BIN);
        command.current_dir(&self.project);
        command.args(["chat", "--state"]).arg(&self.state);
        command.args(["--conversation", &self.conversation]);
        command.arg(message);
        for (key, value) in self.environment() {
            command.env(key, value);
        }
        for key in REMOVED_ENV {
            command.env_remove(key);
        }
        command
    }

    pub fn db(&self) -> Connection {
        let connection = Connection::open_with_flags(
            self.state.join("core.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        connection.busy_timeout(Duration::from_secs(5)).unwrap();
        connection
    }

    pub fn sent_count(&self, text: &str) -> usize {
        let db = self.db();
        let content = Content::new(&self.state.join("core.db"));
        let mut statement = db
            .prepare("SELECT text FROM messages WHERE conversation_id=?1 AND author='user'")
            .unwrap();
        statement
            .query_map([&self.conversation], |row| content.sql_text(row, 0))
            .unwrap()
            .map(Result::unwrap)
            .filter(|message| message == text)
            .count()
    }

    pub fn provider_started(&self) -> bool {
        self.directory.path().join("provider-pids.log").is_file()
    }

    /// The provider process ids the owned launchers recorded so far.
    pub fn provider_pids(&self) -> Vec<i32> {
        match std::fs::read_to_string(self.directory.path().join("provider-pids.log")) {
            Ok(pids) => pids.lines().map(|line| line.parse().unwrap()).collect(),
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("read provider ownership log: {error}"),
        }
    }

    pub fn stop(&mut self) {
        if let Some(daemon) = self.daemon.take() {
            stop_daemon(&self.client, daemon);
            self.assert_providers_reaped();
        }
    }

    fn assert_providers_reaped(&self) {
        assert_providers_reaped_in(self.directory.path());
    }

    fn environment(&self) -> Environment {
        let root = self.directory.path();
        [
            ("ANTISLOP_STATE_ROOT", root.join("r")),
            ("ANTISLOP_CONFIG_DIR", root.join("c")),
            ("HOME", root.join("home")),
            ("TERM", "xterm-256color".into()),
            ("COLORTERM", "truecolor".into()),
            ("LANG", "en_US.UTF-8".into()),
        ]
    }
}

pub(super) type Environment = [(&'static str, PathBuf); 6];

fn config_dir(env: &Environment) -> &Path {
    let named = env.iter().find(|(name, _)| *name == "ANTISLOP_CONFIG_DIR");
    &named.unwrap().1
}

pub(super) fn chat_command(
    project: &Path,
    state: &Path,
    conversation: &str,
    env: Environment,
) -> CommandBuilder {
    let mut command = CommandBuilder::new(BIN);
    command.cwd(project);
    command.args(["chat", "--state"]);
    command.arg(state);
    command.args(["--conversation", conversation]);
    for (key, value) in env {
        command.env(key, value);
    }
    for key in REMOVED_ENV {
        command.env_remove(key);
    }
    command
}

pub(super) fn start_daemon(
    slot: &mut Option<common::ChildGuard>,
    client: &Client,
    project: &Path,
    env: Environment,
    log_path: &Path,
) {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .unwrap();
    let mut command = common::daemon_command(
        project,
        &config_dir(&env).join("settings.toml"),
        client.state_dir(),
        None,
    );
    command
        .current_dir(project)
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .envs(env);
    for key in REMOVED_ENV {
        command.env_remove(key);
    }
    let child = slot.insert(common::ChildGuard::new(command.spawn().unwrap()));
    common::wait_for_daemon(child, client, Some(log_path));
}

pub(super) fn stop_daemon(client: &Client, mut daemon: common::ChildGuard) {
    let state = client.state_dir();
    common::stop_daemon(client);
    daemon.stop();
    assert!(
        daemon.try_wait().unwrap().is_some(),
        "daemon was not reaped: {state:?}"
    );
    assert!(!socket(state).exists(), "owned socket remains: {state:?}");
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .open(state.join("core.lock"))
        .unwrap();
    common::daemon_lock_released_file(&lock).unwrap();
}

/// A killed process may need a moment to go, longest on a busy machine.
fn assert_ends(pid: libc::pid_t) {
    let deadline = Instant::now() + Duration::from_secs(10);
    // SAFETY: signal zero only checks whether the logged child still exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            Instant::now() < deadline,
            "provider {pid} remains alive: {}",
            described(pid)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

/// The parent, the state and the command of a process, to tell which one it is.
fn described(pid: libc::pid_t) -> String {
    let listing = Command::new("ps")
        .args(["-o", "ppid=,stat=,command=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listing.stdout).trim().to_owned()
}

pub(super) fn assert_providers_reaped_in(root: &Path) {
    let log = root.join("provider-pids.log");
    let pids = match std::fs::read_to_string(log) {
        Ok(pids) => pids,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => panic!("read provider ownership log: {error}"),
    };
    for line in pids.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pid: libc::pid_t = trimmed.parse().unwrap();
        assert!(pid > 0);
        assert_ends(pid);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if let Some(mut daemon) = self.daemon.take() {
                common::stop_daemon(&self.client);
                daemon.stop();
            }
        } else {
            self.stop();
        }
    }
}

pub(super) const REMOVED_ENV: &[&str] = &[
    "ANTISLOP_AGENT",
    "ANTISLOP_MCP_TOKEN",
    "ANTISLOP_MCP_URL",
    "ANTISLOP_ASCII",
    "NO_COLOR",
    "LC_ALL",
    "LC_CTYPE",
];

pub(super) fn install_provider(root: &Path) {
    let script = root.join("provider");
    std::fs::write(&script, r#"#!/usr/bin/env python3
import json
print(json.dumps({"type":"item.completed","item":{"type":"agent_message","text":"Foreground provider fixture."}}))
"#).unwrap();
    common::interactive(&script);
    let launcher = root.join("codex");
    std::fs::write(
        &launcher,
        r#"#!/bin/sh
root=$(dirname -- "$0")
if [ -t 0 ]; then printf '%s\n' "$$" >> "$root/provider-pids.log"; fi
exec "$root/provider" "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
}
