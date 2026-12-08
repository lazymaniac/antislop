//! Model listing through provider CLIs under bounded execution.
//!
//! Discovery never adds an Antislop model API and never writes into a CLI's
//! own configuration files: it launches the configured command with no
//! permission, sandbox or approval flags, waits with a deadline, and kills
//! the child (and every process it tagged through the environment) on
//! expiry. `Err` carries the raw failure reason for the configuration
//! editor to surface verbatim.

use super::ProviderKind;
use crate::lean::process_tree;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Wait budget for one discovery invocation before the child is killed.
pub(crate) const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

/// Poll interval while waiting for the listing command to exit.
const POLL: Duration = Duration::from_millis(20);

/// Lists the models the profile's provider CLI reports for `command`.
///
/// `extra_args` are the resolved launch arguments; each provider adapter
/// appends its own listing subcommand after them. A kind whose listing
/// mechanism cannot be confirmed degrades to `Err` so the editor keeps free
/// text.
pub(crate) fn discover_models(
    provider: &ProviderKind,
    command: &Path,
    extra_args: &[String],
    timeout: Duration,
) -> std::result::Result<Vec<String>, String> {
    let Some(list_args) = list_args(provider) else {
        return Err(format!(
            "no model listing for {}; type the model manually",
            provider_name(provider)
        ));
    };
    let marker = process_tree::marker(&state_hint());
    let mut child = Command::new(command)
        .args(extra_args)
        .args(list_args)
        .env(process_tree::MARKER, &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{}: {error}", command.display()))?;
    let pid = child.id() as i32;
    match wait_with_timeout(&mut child, timeout, pid, &marker)? {
        Wait::Exited(status) if status.success() => {
            let mut stdout = String::new();
            if let Some(mut pipe) = child.stdout.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stdout);
            }
            Ok(parse_listing(provider, &stdout))
        }
        Wait::Exited(status) => {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stderr);
            }
            let reason = stderr.trim();
            Err(if reason.is_empty() {
                format!("{} exited with {status}", command.display())
            } else {
                reason.to_owned()
            })
        }
        Wait::TimedOut => Err(format!(
            "{} timed out after {}s; the provider CLI was killed",
            command.display(),
            timeout.as_secs()
        )),
    }
}

enum Wait {
    Exited(ExitStatus),
    TimedOut,
}

fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
    pid: i32,
    marker: &str,
) -> std::result::Result<Wait, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Wait::Exited(status)),
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        if Instant::now() >= deadline {
            // Kill the whole tagged tree, then the child itself: `root` is
            // spared by `kill_descendants`, which leaves it to its owner.
            process_tree::kill_descendants(Some(pid), marker);
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Wait::TimedOut);
        }
        std::thread::sleep(POLL);
    }
}

/// The listing subcommand confirmed for each provider kind. Codex and Claude
/// offer no confirmed non-interactive listing, so they degrade to free text.
fn list_args(provider: &ProviderKind) -> Option<&'static [&'static str]> {
    match provider {
        // `agy models` prints the slug table documented in examples; the
        // OpenCode, Gemini and Pi listing commands were probed read-only
        // against the installed CLIs.
        ProviderKind::Agy | ProviderKind::Opencode => Some(&["models"]),
        ProviderKind::Gemini | ProviderKind::Pi => Some(&["--list-models"]),
        ProviderKind::Codex | ProviderKind::Claude => None,
    }
}

fn provider_name(provider: &ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Agy => "agy",
        ProviderKind::Codex => "codex",
        ProviderKind::Claude => "claude",
        ProviderKind::Gemini => "gemini",
        ProviderKind::Opencode => "opencode",
        ProviderKind::Pi => "pi",
    }
}

fn state_hint() -> PathBuf {
    crate::lean::paths::state_root().unwrap_or_else(|_| PathBuf::from("/"))
}

/// Extracts model identifiers from a CLI listing: the slug table for agy,
/// one id per line for opencode, `id (alias)` lines for gemini, and
/// `provider model` columns for pi.
fn parse_listing(provider: &ProviderKind, stdout: &str) -> Vec<String> {
    let mut models = Vec::new();
    for line in stdout.lines() {
        let line = line.trim_end();
        let candidate = match provider {
            ProviderKind::Gemini => {
                // Model lines read "id (alias)"; headings and indented detail
                // lines carry no alias and describe nothing selectable.
                let Some((id, _)) = line.split_once(" (") else {
                    continue;
                };
                if line.starts_with(char::is_whitespace) {
                    continue;
                }
                id
            }
            ProviderKind::Pi => {
                let mut words = line.split_whitespace();
                let (Some(owner), Some(model)) = (words.next(), words.next()) else {
                    continue;
                };
                if owner == "provider" {
                    continue;
                }
                models.push(format!("{owner}/{model}"));
                continue;
            }
            _ => line.split_whitespace().next().unwrap_or_default(),
        };
        let candidate = candidate.trim();
        if candidate.is_empty() || models.iter().any(|model| model == candidate) {
            continue;
        }
        models.push(candidate.to_owned());
    }
    models
}
