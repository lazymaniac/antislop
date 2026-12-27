#![allow(dead_code)]

use super::fixture::{BIN, CONFIG, REMOVED_ENV, assert_providers_reaped_in, install_provider};
use super::{Foreground, Keyboard};
use crate::common;
use antislop::{
    config::Config,
    lean::{
        Core,
        daemon::{Client, ControlRequest, Request, private_directory, socket},
        paths,
        projects::Projects,
        store::Store,
    },
};
use portable_pty::CommandBuilder;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct ProjectSlot {
    dir: PathBuf,
    state: PathBuf,
    conversation: String,
    client: Client,
    daemon: Option<common::ChildGuard>,
}

/// Two pre-launched project daemons plus one unopened directory sharing an
/// isolated `ANTISLOP_STATE_ROOT`, `ANTISLOP_CONFIG_DIR`, and `HOME`.
pub struct MultiProjectFixture {
    projects: [ProjectSlot; 2],
    unopened_dir: PathBuf,
    state_root: PathBuf,
    config_dir: PathBuf,
    home: PathBuf,
    directory: common::TestDir,
    launches: usize,
}

impl MultiProjectFixture {
    pub fn new() -> Self {
        Self::with_seeds(|_, _| {}, |_, _| {})
    }

    pub fn with_seeds(seed0: impl FnOnce(&Store, &str), seed1: impl FnOnce(&Store, &str)) -> Self {
        Self::build(None, seed0, seed1)
    }

    /// Like [`Self::with_seeds`], but each project gets its own supplied
    /// `antislop.toml` (written verbatim, before its daemon starts) so
    /// workspace-relative launch targets can differ per project.
    pub fn with_configs(
        config0: &str,
        config1: &str,
        seed0: impl FnOnce(&Store, &str),
        seed1: impl FnOnce(&Store, &str),
    ) -> Self {
        Self::build(
            Some((config0.to_string(), config1.to_string())),
            seed0,
            seed1,
        )
    }

    fn build(
        configs: Option<(String, String)>,
        seed0: impl FnOnce(&Store, &str),
        seed1: impl FnOnce(&Store, &str),
    ) -> Self {
        let directory = common::tempdir();
        let root = directory.path();
        let state_root = root.join("r");
        let config_dir = root.join("c");
        let home = root.join("home");
        let p0 = root.join("p0");
        let p1 = root.join("p1");
        let unopened = root.join("unopened");
        for path in [&state_root, &config_dir, &home, &p0, &p1, &unopened] {
            private_directory(path).unwrap();
        }
        let state_root = state_root.canonicalize().unwrap();
        let config_dir = config_dir.canonicalize().unwrap();
        let home = home.canonicalize().unwrap();
        let p0 = p0.canonicalize().unwrap();
        let p1 = p1.canonicalize().unwrap();
        let unopened = unopened.canonicalize().unwrap();

        common::runtime_environment(&p0);
        install_provider(root);
        let config_toml = CONFIG
            .replace(
                "binary = \"codex\"",
                &format!("binary = {:?}", root.join("codex")),
            )
            .replace(
                "binary = \"agy\"",
                &format!("binary = {:?}", root.join("codex")),
            );

        for (idx, dir) in [&p0, &p1, &unopened].into_iter().enumerate() {
            common::initialize_git_project(dir);
            let toml = configs
                .as_ref()
                .and_then(|pair| match idx {
                    0 => Some(&pair.0),
                    1 => Some(&pair.1),
                    _ => None,
                })
                .cloned()
                .unwrap_or_else(|| config_toml.clone());
            std::fs::write(dir.join("antislop.toml"), toml).unwrap();
        }

        let slot0 = prepare_slot(&state_root, p0, seed0);
        let slot1 = prepare_slot(&state_root, p1, seed1);

        let remembered = Projects::at(&config_dir);
        remembered.remember(&slot1.dir).unwrap();
        remembered.remember(&slot0.dir).unwrap();

        let mut fixture = Self {
            projects: [slot0, slot1],
            unopened_dir: unopened,
            state_root,
            config_dir,
            home,
            directory,
            launches: 0,
        };
        fixture.start_daemon(0);
        fixture.start_daemon(1);
        fixture
    }

    pub fn project_dir(&self, idx: usize) -> &Path {
        &self.projects[idx].dir
    }

    pub fn unopened_dir(&self) -> &Path {
        &self.unopened_dir
    }

    pub fn client(&self, idx: usize) -> &Client {
        &self.projects[idx].client
    }

    pub fn conversation(&self, idx: usize) -> &str {
        &self.projects[idx].conversation
    }

    pub fn state_dir(&self, idx: usize) -> &Path {
        &self.projects[idx].state
    }

    pub fn unopened_state_dir(&self) -> PathBuf {
        // A new project's state is named after its directory; the pre-launched
        // ones keep the identity-hash layout of earlier versions.
        self.state_root
            .join("projects")
            .join(self.unopened_dir.file_name().unwrap())
    }

    pub fn foreground(
        &mut self,
        project_idx: usize,
        cols: u16,
        rows: u16,
        keyboard: Keyboard,
    ) -> Foreground {
        self.foreground_with(project_idx, cols, rows, keyboard, |_| {})
    }

    pub fn foreground_with(
        &mut self,
        project_idx: usize,
        cols: u16,
        rows: u16,
        keyboard: Keyboard,
        options: impl FnOnce(&mut CommandBuilder),
    ) -> Foreground {
        let slot = &self.projects[project_idx];
        let mut command = CommandBuilder::new(BIN);
        command.cwd(&slot.dir);
        command.args(["chat", "--state"]);
        command.arg(&slot.state);
        command.args(["--conversation", &slot.conversation]);
        for (key, value) in self.environment() {
            command.env(key, value);
        }
        for key in REMOVED_ENV {
            command.env_remove(key);
        }
        options(&mut command);
        self.launches += 1;
        let log = self
            .directory
            .path()
            .join(format!("foreground-{}.log", self.launches));
        Foreground::spawn(command, cols, rows, keyboard, log)
    }

    fn start_daemon(&mut self, idx: usize) {
        let env = self.environment();
        let log_path = self.directory.path().join(format!("daemon-{idx}.log"));
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        let slot = &mut self.projects[idx];
        let mut command = Command::new(BIN);
        command
            .arg("__core")
            .arg(&slot.dir)
            .arg(slot.dir.join("antislop.toml"))
            .arg(&slot.state)
            .current_dir(&slot.dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        for (key, value) in env {
            command.env(key, value);
        }
        for key in REMOVED_ENV {
            command.env_remove(key);
        }
        slot.daemon = Some(common::ChildGuard::new(command.spawn().unwrap()));
        common::wait_until(
            &format!("multi-project daemon {idx} readiness (see daemon-{idx}.log)"),
            || {
                let child = slot.daemon.as_mut().unwrap();
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "multi-project daemon {idx} exited; see daemon-{idx}.log"
                );
                slot.client
                    .call(&Request::Control(ControlRequest::Identity))
                    .is_ok()
            },
        );
    }

    pub fn stop(&mut self) {
        for (idx, slot) in self.projects.iter_mut().enumerate() {
            if let Some(mut daemon) = slot.daemon.take() {
                common::stop_daemon(&slot.client);
                daemon.stop();
                assert!(
                    daemon.try_wait().unwrap().is_some(),
                    "multi-project daemon {idx} was not reaped"
                );
                assert!(
                    !socket(&slot.state).exists(),
                    "multi-project daemon {idx} owned socket remains"
                );
                common::daemon_lock_released_file(
                    &std::fs::OpenOptions::new()
                        .write(true)
                        .open(slot.state.join("core.lock"))
                        .unwrap(),
                )
                .unwrap();
            }
        }
        self.stop_unopened_daemon(false);
        assert_providers_reaped_in(self.directory.path());
    }

    fn stop_unopened_daemon(&self, best_effort: bool) {
        let mut unopened_state = self.unopened_state_dir();
        if unopened_state.exists() {
            unopened_state = unopened_state.canonicalize().unwrap_or(unopened_state);
        }
        let sock = socket(&unopened_state);
        let lock = unopened_state.join("core.lock");
        if !unopened_state.exists() && !sock.exists() {
            return;
        }
        let client = Client::at(&unopened_state);
        common::stop_daemon(&client);
        if best_effort {
            return;
        }
        assert!(
            !sock.exists(),
            "unopened_dir owned socket remains: {}",
            sock.display()
        );
        if lock.exists() {
            common::daemon_lock_released_file(
                &std::fs::OpenOptions::new().write(true).open(&lock).unwrap(),
            )
            .unwrap();
        }
    }

    fn environment(&self) -> [(&'static str, PathBuf); 6] {
        [
            ("ANTISLOP_STATE_ROOT", self.state_root.clone()),
            ("ANTISLOP_CONFIG_DIR", self.config_dir.clone()),
            ("HOME", self.home.clone()),
            ("TERM", "xterm-256color".into()),
            ("COLORTERM", "truecolor".into()),
            ("LANG", "en_US.UTF-8".into()),
        ]
    }
}

impl Default for MultiProjectFixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MultiProjectFixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            for slot in &mut self.projects {
                if let Some(mut daemon) = slot.daemon.take() {
                    common::stop_daemon(&slot.client);
                    daemon.stop();
                }
            }
            self.stop_unopened_daemon(true);
        } else {
            self.stop();
        }
    }
}

fn state_in_root(state_root: &Path, project: &Path) -> PathBuf {
    state_root
        .join("projects")
        .join(project.file_name().unwrap())
}

fn prepare_slot(state_root: &Path, dir: PathBuf, seed: impl FnOnce(&Store, &str)) -> ProjectSlot {
    let state = state_in_root(state_root, &dir);
    private_directory(&state).unwrap();
    let state = state.canonicalize().unwrap();
    let identity = paths::project_identity(&dir).unwrap();
    std::fs::write(state.join(".project-id"), identity).unwrap();
    let config_path = dir.join("antislop.toml");
    let core = Core::open(&state, Config::load(&config_path).unwrap()).unwrap();
    let conversation = core.start(&dir).unwrap().id;
    seed(&core.store, &conversation);
    drop(core);
    let client = Client::at(&state);
    ProjectSlot {
        dir,
        state,
        conversation,
        client,
        daemon: None,
    }
}
