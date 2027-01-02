//! A turn parked on a provider limit wakes by itself after the daemon is
//! killed and a new one starts.
use super::{common, fake_codex, init_project, kill_daemon};
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Stdio},
};

const QUESTION: &str = "parked question";

/// A project whose CLI shows a usage limit for every prompt until
/// `codex.refusal` is removed.
fn limited_project(dir: &Path) {
    init_project(&dir.join("project"));
    let codex = fake_codex(dir);
    let config = common::fixture_config_toml(&codex, None);
    std::fs::write(dir.join("settings.toml"), config).unwrap();
    let home = dir.join("codex-home");
    for (suffix, text) in [
        (
            "refusal",
            "■ You’ve hit your usage limit. Try again later.\n",
        ),
        ("refuse_times", "1000000"),
        ("rollouts", "parked-session"),
        ("codex_home", home.to_str().unwrap()),
    ] {
        std::fs::write(codex.with_extension(suffix), text).unwrap();
    }
}

/// The frontend, and through it every daemon it starts, probes each second.
fn frontend(dir: &Path) -> common::ChildGuard {
    let project = dir.join("project");
    common::runtime_environment(&project);
    common::assert_test_socket(Path::new("../state"), &project);
    Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(&project)
        .args(["chat", "--state", "../state"])
        .env("ANTISLOP_CONFIG_DIR", dir)
        .arg(QUESTION)
        .env("ANTISLOP_PARK_GRACE_SECS", "1")
        .env("ANTISLOP_PARK_POLL_SECS", "1")
        .env("CODEX_HOME", dir.join("codex-home"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap()
}

/// The turn and text of every prompt typed into the CLI.
fn prompts(dir: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(dir.join("codex.prompts"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .map(|record| {
            let text = |key: &str| record[key].as_str().unwrap_or_default().to_owned();
            (text("turn"), text("prompt"))
        })
        .collect()
}

fn assert_resumed_once(dir: &Path) {
    let prompts = prompts(dir);
    let turn = &prompts[0].0;
    assert!(prompts.iter().all(|(id, _)| id == turn), "{prompts:?}");
    let original = prompts.iter().filter(|(_, text)| text.contains(QUESTION));
    assert_eq!(original.count(), 1, "{prompts:?}");
    let runs = std::fs::read_to_string(dir.join("calls.log")).unwrap();
    assert_eq!(runs.matches("\n---\n").count(), 1, "{runs}");
}

#[test]
fn parked_turn_wakes_after_a_daemon_restart() {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    limited_project(dir);
    let frontend = frontend(dir);
    // The second prompt is a probe, so the park is recorded.
    common::wait_until("the turn never parked", || prompts(dir).len() > 1);
    kill_daemon(dir);
    std::fs::remove_file(dir.join("codex.refusal")).unwrap();

    let output = frontend.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(!stdout.contains("paused so you can change"), "{stdout}");
    assert_eq!(stdout.matches("answer: ").count(), 1, "{stdout}");
    assert_resumed_once(dir);
}
