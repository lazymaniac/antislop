//! What a CLI turn is run with and what comes back. The agent works in a
//! directory with its own tools; the runtime types the prompt into the CLI's
//! terminal (`native.rs`) and receives the answer through the MCP gateway.

mod errors;
#[cfg(test)]
pub(crate) mod shell_group;
pub(crate) use errors::persisted_error;
#[cfg(test)]
use errors::redact_error;
pub use errors::{OUTPUT, clip, clip_tail};

use crate::config::ProviderKind;
use crate::{Result, invalid};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Spec {
    pub provider: ProviderKind,
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub cwd: PathBuf,
    /// Durable runtime files; never derived from the disposable working directory.
    pub runtime: PathBuf,
    /// Additional directories explicitly provided by the runtime.
    pub add_dirs: Vec<PathBuf>,

    /// The CLI's own session/conversation ID from an earlier turn.
    pub resume: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub session: Option<String>,
    pub text: String,
}

const GRACE: Duration = Duration::from_secs(3);

/// Where a prompt is in its transport lifecycle.  These states are
/// deliberately conservative: a missing gateway call or a quiet terminal is
/// never proof that a prompt was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmissionState {
    ProvenUnsubmitted,
    PossiblySubmitted,
    Accepted,
    Completed,
}

/// The original prompt and a later continuation (for example a re-run after
/// a park) have different duplicate-work semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptOrigin {
    Original,
    Continuation,
}

/// A fresh provider-limit stop: the turn was not completed, but the CLI
/// is still live and the limit may clear at `reset_at_ms` (or, when the
/// provider names no parseable reset time, by polling).
#[derive(Debug, Clone, PartialEq)]
pub struct ParkedBlock {
    pub reset_at_ms: Option<i64>,
    pub raw_line: String,
    pub raw_screen: String,
    /// The transport state at the refusal, including whether any PTY write
    /// was attempted. What a wake may type is decided by the durable
    /// submission record, not by this copy.
    pub submission_state: SubmissionState,
    pub submission_evidence: Vec<String>,
    pub prompt_origin: PromptOrigin,
}

/// What one `Session::run` produced: a completed turn, or a fresh
/// provider limit that parked it without ending the session.
#[derive(Debug, Clone, PartialEq)]
pub enum RunOutcome {
    Completed(Outcome),
    Parked(ParkedBlock),
}

/// Ends the process group of a turn left running by a daemon that died, if
/// `pid` still is that turn's CLI: a group leader running `provider`, started
/// when the turn did. A process that only reused the number is left alone.
/// Returns whether the group was ended.
pub fn reap(pid: u32, started_ms: i64, provider: &str) -> bool {
    reap_all(&[(pid, started_ms, provider)], || ()).0
}

pub(crate) fn reap_all<S: AsRef<str>, T>(
    processes: &[(u32, i64, S)],
    meanwhile: impl FnOnce() -> T,
) -> (bool, T) {
    let mut groups: Vec<i32> = processes
        .iter()
        .filter_map(|(pid, started_ms, provider)| {
            let pid = i32::try_from(*pid).ok()?;
            is_original_cli(pid, *started_ms, provider.as_ref()).then_some(pid)
        })
        .collect();
    groups.sort_unstable();
    groups.dedup();
    let found = !groups.is_empty();
    signal_groups(&groups, libc::SIGTERM);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| kill_survivors(groups));
        meanwhile()
    });
    (found, result)
}

/// End a verified recorded validator after a daemon restart without escalation.
pub(crate) fn terminate_validator(pid: u32, started_ms: i64, executable: &str) {
    if let Ok(pid) = i32::try_from(pid)
        && is_original_cli(pid, started_ms, executable)
    {
        // SAFETY: original group identity and start time were verified above.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
    }
}

fn is_original_cli(pid: i32, started_ms: i64, provider: &str) -> bool {
    // SAFETY: getpgid only reads the process table.
    if pid <= 1 || unsafe { libc::getpgid(pid) } != pid {
        return false;
    }
    let Ok(output) = Command::new("ps")
        .args(["-o", "etime=", "-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    let line = String::from_utf8_lossy(&output.stdout);
    let line = line.trim();
    let (elapsed, command) = line.split_once(' ').unwrap_or((line, ""));
    let Some(elapsed) = elapsed_seconds(elapsed) else {
        return false;
    };
    let now = super::store::now_ms();
    let began = now - elapsed * 1000;
    // `ps` counts whole seconds and the CLI starts just after its turn.
    (began - started_ms).abs() <= 5_000 && command.contains(provider)
}

fn signal_groups(groups: &[i32], signal: i32) {
    for &pid in groups {
        // SAFETY: signals a process group verified by `is_original_cli`.
        unsafe { libc::kill(-pid, signal) };
    }
}

fn kill_survivors(mut groups: Vec<i32>) {
    let deadline = Instant::now() + GRACE;
    while !groups.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: signal 0 only checks that the group still exists.
        groups.retain(|&pid| unsafe { libc::kill(-pid, 0) } == 0);
    }
    signal_groups(&groups, libc::SIGKILL);
}

/// `ps` elapsed time, `[[dd-]hh:]mm:ss`, in seconds.
fn elapsed_seconds(text: &str) -> Option<i64> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<i64>().ok()?, clock),
        None => (0, text),
    };
    let mut seconds = 0;
    for part in clock.split(':') {
        seconds = seconds * 60 + part.parse::<i64>().ok()?;
    }
    Some(days * 86_400 + seconds)
}

pub(super) fn supports_mcp_images(provider: ProviderKind) -> bool {
    use ProviderKind::{Claude, Codex, Gemini};
    matches!(provider, Codex | Claude | Gemini)
}

pub fn name(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Agy => "agy",
        ProviderKind::Codex => "codex",
        ProviderKind::Claude => "claude",
        ProviderKind::Gemini => "gemini",
        ProviderKind::Opencode => "opencode",
        ProviderKind::Pi => "pi",
    }
}

pub(crate) fn provider(name: &str) -> Result<ProviderKind> {
    serde_json::from_value(name.into()).map_err(|_| invalid(format!("unknown provider {name}")))
}

#[cfg(test)]
mod tests {
    use super::super::store::now_ms;
    use super::shell_group::ShellGroup;
    use super::*;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Command;

    #[test]
    fn a_recorded_provider_name_reads_back_as_its_provider() {
        for kind in [
            ProviderKind::Agy,
            ProviderKind::Codex,
            ProviderKind::Claude,
            ProviderKind::Gemini,
            ProviderKind::Opencode,
            ProviderKind::Pi,
        ] {
            assert_eq!(provider(name(kind)).unwrap(), kind);
        }
        let error = provider("nobody").unwrap_err().to_string();
        assert!(error.contains("unknown provider nobody"), "{error}");
    }

    #[test]
    fn persisted_diagnostics_keep_causes_and_redact_credentials() {
        let raw = "codex exited with status 7: login required https://user:file-only-password@host/token=encoded-secret password: hidden token=encoded Bearer   abcdef";
        let stored = redact_error(raw, std::iter::empty());
        for secret in [
            "file-only-password",
            "encoded-secret",
            "hidden",
            "abcdef",
            "token=encoded",
        ] {
            assert!(!stored.contains(secret), "{stored}");
        }
        assert!(stored.contains("codex exited with status 7: login required"));
        for cause in [
            "already has an active writer",
            "thread-store conflict",
            "login required",
        ] {
            assert_eq!(persisted_error(cause), cause);
        }
        assert_eq!(
            redact_error(
                "failure: abcdefgh",
                ["abc".into(), "abcdefgh".into()].into_iter()
            ),
            "failure: [REDACTED]"
        );
    }

    #[test]
    fn long_output_is_clipped_and_marked() {
        let long = "x".repeat(OUTPUT + 500);
        let clipped = clip(&long, OUTPUT);
        assert!(clipped.ends_with("…[truncated]"));
        assert!(clipped.chars().count() < OUTPUT + 20);
        assert_eq!(clip("short\n", OUTPUT), "short");
    }

    #[test]
    fn elapsed_times_read_as_ps_writes_them() {
        assert_eq!(elapsed_seconds("00:07"), Some(7));
        assert_eq!(elapsed_seconds("03:02:01"), Some(3 * 3600 + 121));
        assert_eq!(elapsed_seconds("2-00:00:05"), Some(2 * 86_400 + 5));
        assert_eq!(elapsed_seconds("x"), None);
    }

    #[test]
    fn only_the_turns_own_process_group_is_reaped() {
        let spawn = || {
            Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap()
        };
        let mut other = spawn();
        // Started an hour before the turn: a reused number, not the turn.
        assert!(!reap(other.id(), now_ms() - 3_600_000, "sleep"));
        assert!(!reap(other.id(), now_ms(), "codex"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
        let mut orphan = spawn();
        assert!(reap(orphan.id(), now_ms(), "sleep"));
        orphan.wait().unwrap();
    }

    #[test]
    fn groups_are_terminated_together_and_only_survivors_are_killed() {
        let directory = tempfile::tempdir().unwrap();
        let mut stubborn = ShellGroup::start(directory.path(), "stubborn", "");
        let mut polite = ShellGroup::start(directory.path(), "polite", "sleep 0.5; exit 7");
        let now = now_ms();
        let records = [&stubborn, &polite].map(|group| (group.0.id(), now, "sh"));
        let started = Instant::now();
        let (found, (status, polite_exit)) =
            reap_all(&records, || (polite.0.wait().unwrap(), started.elapsed()));
        assert_eq!(status.code(), Some(7));
        assert!(polite_exit < GRACE, "{polite_exit:?}");
        assert!(found && started.elapsed() >= GRACE);
        assert_eq!(stubborn.0.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[test]
    fn a_prompt_keeps_its_end() {
        let text = format!("{}END", "x".repeat(5000));
        let clipped = clip_tail(&text, OUTPUT);
        assert!(clipped.starts_with("[truncated]…"));
        assert!(clipped.ends_with("xxxEND"));
        assert_eq!(clip_tail("short", OUTPUT), "short");
    }
}
