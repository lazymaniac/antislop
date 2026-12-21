//! Model listing through provider CLIs under bounded execution, with a
//! built-in catalog fallback.
//!
//! Discovery never adds an Antislop model API and never writes into a CLI's
//! own configuration files: it launches the configured command with no
//! permission, sandbox or approval flags, waits with a deadline, and kills
//! the child (and every process it tagged through the environment) on
//! expiry. A live listing that fails, parses empty, or belongs to a kind
//! without a confirmed listing (codex, claude) falls back to the compiled-in
//! [`catalog_models`](super::catalog::catalog_models); `ModelListing::failure`
//! carries the raw failure reason verbatim for the configuration editor to
//! surface.

use super::ProviderKind;
use super::catalog::catalog_models;
use crate::lean::process_tree;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Where a resolved listing came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingSource {
    /// Parsed from a successful provider CLI listing.
    Live,
    /// The compiled-in curated catalog.
    Catalog,
}

/// One resolved model listing: the candidates, where they came from, and the
/// raw failure reason when the live path did not produce them.
#[derive(Debug, Clone)]
pub struct ModelListing {
    pub models: Vec<String>,
    pub source: ListingSource,
    /// Raw verbatim CLI stderr/exit/timeout text when a live listing failed
    /// or parsed empty; None when the catalog is primary (codex/claude) or
    /// the live listing succeeded.
    pub failure: Option<String>,
}

/// Wait budget for one discovery invocation before the child is killed.
pub(crate) const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

/// Poll interval while waiting for the listing command to exit.
const POLL: Duration = Duration::from_millis(20);

/// The catalog candidates as owned model ids.
fn catalog_listing(provider: &ProviderKind) -> Vec<String> {
    catalog_models(provider)
        .iter()
        .map(|model| (*model).to_owned())
        .collect()
}

/// Lists the models for the profile's provider: the live CLI listing where
/// one is confirmed and succeeds, the built-in catalog otherwise.
///
/// `extra_args` are the resolved launch arguments; each provider adapter
/// appends its own listing subcommand after them. Codex and Claude offer no
/// confirmed non-interactive listing and resolve straight to the catalog;
/// a live listing that fails or parses empty falls back to it, with the raw
/// failure reason in [`ModelListing::failure`].
///
/// `directory` is the canonical execution directory of the owning project.
/// When present the child runs with `Command::current_dir(directory)` so a
/// relative configured binary resolves against the owner, never against
/// the frontend's process cwd or the directory of a (possibly global)
/// configuration file. `None` preserves the caller's cwd for direct
/// library-style callers.
pub(crate) fn discover_models(
    provider: &ProviderKind,
    command: &Path,
    extra_args: &[String],
    timeout: Duration,
    directory: Option<&Path>,
) -> ModelListing {
    let list_args: &'static [&'static str] = match provider {
        // `agy models` prints the slug table documented in examples; the
        // OpenCode, Gemini and Pi listing commands were probed read-only
        // against the installed CLIs.
        ProviderKind::Agy | ProviderKind::Opencode => &["models"],
        ProviderKind::Gemini | ProviderKind::Pi => &["--list-models"],
        ProviderKind::Codex | ProviderKind::Claude => {
            return ModelListing {
                models: catalog_listing(provider),
                source: ListingSource::Catalog,
                failure: None,
            };
        }
    };
    let fallback = |failure: String| ModelListing {
        models: catalog_listing(provider),
        source: ListingSource::Catalog,
        failure: Some(failure),
    };
    let marker = process_tree::marker(&state_hint());
    // A bare relative name is searched on PATH, not in the child's cwd,
    // so a wrapper present in the owning project must be named by its
    // owner-joined path; otherwise the original name (and PATH) is kept.
    let owned = directory
        .filter(|directory| !directory.as_os_str().is_empty())
        .filter(|_| command.is_relative())
        .map(|directory| directory.join(command))
        .filter(|joined| joined.exists())
        .unwrap_or_else(|| command.to_owned());
    let mut launch = Command::new(&owned);
    if let Some(directory) = directory.filter(|directory| !directory.as_os_str().is_empty()) {
        launch.current_dir(directory);
    }
    let mut child = match launch
        .args(extra_args)
        .args(list_args)
        .env(process_tree::MARKER, &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return fallback(format!("{}: {error}", command.display())),
    };
    let pid = child.id() as i32;
    let waited = wait_with_timeout(&mut child, timeout, pid, &marker);
    match waited {
        Ok(Wait::Exited(status)) if status.success() => {
            let mut stdout = String::new();
            if let Some(mut pipe) = child.stdout.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stdout);
            }
            let models = parse_listing(provider, &stdout);
            if models.is_empty() {
                fallback("No models reported by the provider CLI.".into())
            } else {
                ModelListing {
                    models,
                    source: ListingSource::Live,
                    failure: None,
                }
            }
        }
        Ok(Wait::Exited(status)) => {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                use std::io::Read;
                let _ = pipe.read_to_string(&mut stderr);
            }
            let reason = stderr.trim();
            fallback(if reason.is_empty() {
                format!("{} exited with {status}", command.display())
            } else {
                reason.to_owned()
            })
        }
        Ok(Wait::TimedOut) => fallback(format!(
            "{} timed out after {}s; the provider CLI was killed",
            command.display(),
            timeout.as_secs()
        )),
        Err(error) => fallback(error),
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
