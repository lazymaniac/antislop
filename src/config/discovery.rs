//! Model listing through provider CLIs under bounded execution, with a
//! built-in catalog fallback.
//!
//! Discovery never adds an Antislop model API and never writes into a CLI's
//! own configuration files: it launches the configured command with no
//! permission, sandbox or approval flags, in its own process group, tagged
//! with a marker scoped to the owning project, drains stdout and stderr
//! concurrently while it runs, waits with a deadline, and kills the child
//! (and every process it tagged through the environment) on expiry,
//! cancellation, or frontend shutdown. A live listing that fails, parses
//! empty, or belongs to a kind without a confirmed listing (codex, claude)
//! falls back to the compiled-in
//! [`catalog_models`](super::catalog::catalog_models); `ModelListing::failure`
//! carries the raw failure reason verbatim for the configuration editor to
//! surface.

use super::ProviderKind;
use super::catalog::catalog_models;
use crate::lean::process_tree;
use std::collections::HashSet;
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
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

/// Grace period after the child exits for its pipe readers to finish on
/// their own before a descendant holding a pipe is reaped.
const READER_GRACE: Duration = Duration::from_millis(200);

/// Maximum length of one stdout line kept for parsing; longer lines are
/// drained and discarded, so a pathological line cannot grow memory.
const MAX_LINE_BYTES: usize = 16 * 1024;

/// Maximum distinct models retained from a listing; further candidates are
/// drained and discarded, keeping candidate storage bounded.
const MAX_MODELS: usize = 1024;

/// Maximum stderr bytes retained (as a tail); older bytes are dropped while
/// draining continues, and truncation is noted in the failure reason.
const MAX_STDERR_BYTES: usize = 16 * 1024;

/// Ownership of one in-flight discovery child: the cancellation flag and
/// the registered child pid/marker. Created and registered by the frontend
/// before the worker thread is launched, so a cancel issued at any point —
/// before spawn, while spawning, running, or after exit — reaches the
/// child through its process group and marker.
#[derive(Debug, Default)]
pub(crate) struct DiscoveryControl {
    cancelled: AtomicBool,
    child: Mutex<Option<OwnedChild>>,
}

#[derive(Debug)]
struct OwnedChild {
    pid: i32,
    marker: String,
    reaped: bool,
}

impl DiscoveryControl {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.kill_owned();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub(super) fn register(&self, pid: i32, marker: &str) {
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(OwnedChild {
            pid,
            marker: marker.to_owned(),
            reaped: false,
        });
    }

    pub(super) fn try_wait(&self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
        let mut owned = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let status = child.try_wait()?;
        if status.is_some()
            && let Some(owned) = owned.as_mut()
        {
            owned.reaped = true;
        }
        Ok(status)
    }

    fn retire(&self) {
        if let Some(owned) = self
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            owned.reaped = true;
        }
    }

    fn release(&self) {
        if let Some(owned) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            process_tree::kill_reaped(owned.pid, &owned.marker);
        }
    }

    #[cfg(test)]
    pub(crate) fn owns_child(&self) -> bool {
        self.child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn kill_owned(&self) {
        if let Some(owned) = self
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if owned.reaped {
                process_tree::kill_reaped(owned.pid, &owned.marker);
            } else {
                process_tree::kill_tree(owned.pid, &owned.marker);
            }
        }
    }
}

/// One frontend-owned discovery worker: its [`DiscoveryControl`] plus the
/// worker thread. The frontend keeps every live run so quit, error, and
/// drop paths can cancel and join them instead of abandoning a detached
/// thread and its child.
pub(crate) struct DiscoveryRun {
    pub(crate) control: Arc<DiscoveryControl>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DiscoveryRun {
    pub(crate) fn start<F>(
        control: Arc<DiscoveryControl>,
        provider: ProviderKind,
        command: PathBuf,
        args: Vec<String>,
        timeout: Duration,
        directory: Option<PathBuf>,
        on_done: F,
    ) -> Self
    where
        F: FnOnce(ModelListing) + Send + 'static,
    {
        let run_control = control.clone();
        let thread = std::thread::spawn(move || {
            let listing = discover_models_with_control(
                &provider,
                &command,
                &args,
                timeout,
                directory.as_deref(),
                &run_control,
            );
            if !run_control.is_cancelled() {
                on_done(listing);
            }
        });
        Self {
            control,
            thread: Some(thread),
        }
    }

    pub(crate) fn cancel(&self) {
        self.control.cancel();
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
    }

    /// Cancel the run and join its worker within `grace`; returns whether
    /// the worker actually finished. A worker that survives the grace
    /// period has had its child killed, so dropping the handle abandons no
    /// process, only a thread that is already exiting.
    pub(crate) fn shutdown(&mut self, grace: Duration) -> bool {
        self.cancel();
        let deadline = Instant::now() + grace;
        while !self.is_finished() && Instant::now() < deadline {
            std::thread::sleep(POLL);
        }
        if self.is_finished() {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            true
        } else {
            false
        }
    }
}

impl Drop for DiscoveryRun {
    fn drop(&mut self) {
        // Backstop for paths that never call shutdown: kill the child now;
        // the worker sees the flag and exits without delivering.
        self.control.cancel();
    }
}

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
/// When present the child runs with `Command::current_dir(directory)`, and
/// an explicit relative command containing a path separator (such as
/// `./wrapper` or `bin/wrapper`) is joined to `directory` so it resolves
/// against the owner rather than the frontend's process cwd or the
/// directory of a (possibly global) configuration file. Bare command names
/// (no path separator) are always looked up on `PATH` and never resolved
/// from the project directory; absolute paths are used unchanged. `None`
/// preserves the caller's cwd for direct library-style callers.
#[cfg(test)]
pub(crate) fn discover_models(
    provider: &ProviderKind,
    command: &Path,
    extra_args: &[String],
    timeout: Duration,
    directory: Option<&Path>,
) -> ModelListing {
    discover_models_with_control(
        provider,
        command,
        extra_args,
        timeout,
        directory,
        &DiscoveryControl::new(),
    )
}

fn discover_models_with_control(
    provider: &ProviderKind,
    command: &Path,
    extra_args: &[String],
    timeout: Duration,
    directory: Option<&Path>,
    control: &DiscoveryControl,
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
    if control.is_cancelled() {
        return fallback("Discovery cancelled before the provider CLI started.".into());
    }
    let marker = process_tree::marker(&discovery_state_hint(directory));
    // Join only explicit relative paths (those with a path separator,
    // matching `find_executable` in `lean::doctor`) to the owning project
    // directory. Bare names go through PATH so a project file named like a
    // provider (e.g. `./opencode`, `./agy`) can never shadow the PATH
    // executable; absolute paths are used unchanged.
    let owned = directory
        .filter(|directory| !directory.as_os_str().is_empty())
        .filter(|_| command.is_relative() && command.components().count() > 1)
        .map(|directory| directory.join(command))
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
        .process_group(0)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            // A spawn error leaves no child: nothing to reap, and a
            // concurrent cancel has nothing to kill.
            return fallback(format!("{}: {error}", command.display()));
        }
    };
    let pid = child.id() as i32;
    control.register(pid, &marker);
    // A cancel racing the spawn kills the just-registered child here
    // instead of leaving it to run to the deadline.
    if control.is_cancelled() {
        process_tree::kill_tree(pid, &marker);
        control.retire();
        let _ = child.kill();
        let _ = child.wait();
        control.release();
        return fallback("Discovery cancelled before the provider CLI started.".into());
    }
    // Drain both pipes concurrently from the start: waiting first would
    // deadlock once a stream fills the OS pipe buffer.
    let (Some(stdout_pipe), Some(stderr_pipe)) = (child.stdout.take(), child.stderr.take()) else {
        process_tree::kill_tree(pid, &marker);
        control.retire();
        let _ = child.kill();
        let _ = child.wait();
        control.release();
        return fallback(format!("{}: missing piped output", command.display()));
    };
    let stdout_provider = *provider;
    let stop_readers = Arc::new(AtomicBool::new(false));
    let stdout_stop = Arc::clone(&stop_readers);
    let stderr_stop = Arc::clone(&stop_readers);
    let stdout_reader =
        thread::spawn(move || drain_stdout(&stdout_provider, stdout_pipe, &stdout_stop));
    let stderr_reader = thread::spawn(move || drain_stderr(stderr_pipe, &stderr_stop));
    let waited = wait_with_timeout(&mut child, timeout, pid, &marker, control);
    // On exit a descendant may still hold a pipe open; give readers a
    // short grace, reap the owned tree, and if an unowned process still
    // holds or writes to a pipe, stop draining so the readers exit and
    // release their pipe ends within the deadline.
    reap_readers(
        &mut child,
        pid,
        &marker,
        &waited,
        &stop_readers,
        &stdout_reader,
        &stderr_reader,
    );
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    control.release();
    match waited {
        Ok(Wait::Exited(status)) if status.success() => {
            if stdout.models.is_empty() {
                fallback("No models reported by the provider CLI.".into())
            } else {
                ModelListing {
                    models: stdout.models,
                    source: ListingSource::Live,
                    failure: None,
                }
            }
        }
        Ok(Wait::Exited(status)) => {
            let reason = stderr.text.trim();
            let failure = if stderr.truncated {
                format!("[stderr truncated to last {MAX_STDERR_BYTES} bytes]\n{reason}")
            } else if reason.is_empty() {
                format!("{} exited with {status}", command.display())
            } else {
                reason.to_owned()
            };
            fallback(failure)
        }
        Ok(Wait::TimedOut) => fallback(format!(
            "{} timed out after {}s; the provider CLI was killed",
            command.display(),
            timeout.as_secs()
        )),
        Ok(Wait::Cancelled) => fallback("Discovery cancelled; the provider CLI was killed.".into()),
        Err(error) => fallback(error),
    }
}

enum Wait {
    Exited(ExitStatus),
    TimedOut,
    Cancelled,
}

fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
    pid: i32,
    marker: &str,
    control: &DiscoveryControl,
) -> std::result::Result<Wait, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match control.try_wait(child) {
            Ok(Some(status)) => return Ok(Wait::Exited(status)),
            Ok(None) => {}
            Err(error) => {
                process_tree::kill_tree(pid, marker);
                control.retire();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
        if control.is_cancelled() {
            process_tree::kill_tree(pid, marker);
            control.retire();
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Wait::Cancelled);
        }
        if Instant::now() >= deadline {
            // Kill the whole tagged tree, then the child itself: the
            // process group plus the marker reach descendants the parent
            // links have lost, and `child.kill` reaps the root.
            process_tree::kill_tree(pid, marker);
            control.retire();
            let _ = child.kill();
            let _ = child.wait();
            // Second sweep: a grandchild may have re-parented mid-kill.
            process_tree::kill_reaped(pid, marker);
            return Ok(Wait::TimedOut);
        }
        std::thread::sleep(POLL);
    }
}

/// After the child has exited (or been killed), collect the drain threads:
/// briefly wait for them to see EOF, reap the owned tree and wait again,
/// then signal the readers to stop so a pipe held or continuously written
/// by an unowned detached process cannot block the caller.
fn reap_readers(
    child: &mut Child,
    pid: i32,
    marker: &str,
    waited: &Result<Wait, String>,
    stop_readers: &AtomicBool,
    stdout: &JoinHandle<StdoutCapture>,
    stderr: &JoinHandle<StderrCapture>,
) {
    if !matches!(waited, Ok(Wait::Exited(_))) {
        // Timeout, cancellation, and wait errors already killed the owned
        // tree and discard pipe output; stop readers immediately so joins
        // finish within one poll interval.
        stop_readers.store(true, Ordering::Release);
        return;
    }
    wait_for_readers(stdout, stderr, READER_GRACE);
    if stdout.is_finished() && stderr.is_finished() {
        return;
    }
    process_tree::kill_reaped(pid, marker);
    let _ = child.kill();
    let _ = child.wait();
    process_tree::kill_reaped(pid, marker);
    wait_for_readers(stdout, stderr, READER_GRACE);
    if !(stdout.is_finished() && stderr.is_finished()) {
        stop_readers.store(true, Ordering::Release);
    }
}

fn wait_for_readers(
    stdout: &JoinHandle<StdoutCapture>,
    stderr: &JoinHandle<StderrCapture>,
    grace: Duration,
) {
    let deadline = Instant::now() + grace;
    while !(stdout.is_finished() && stderr.is_finished()) && Instant::now() < deadline {
        thread::sleep(POLL);
    }
}

enum ReadStep {
    Data(usize),
    Eof,
    Stopped,
}

fn set_nonblocking(fd: RawFd) -> bool {
    // SAFETY: `fd` is a valid open pipe descriptor owned by the caller.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return false;
        }
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    }
}

fn poll_readable(fd: RawFd, timeout: Duration) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: `pfd` is a valid stack-allocated `pollfd` for one descriptor.
    unsafe { libc::poll(&mut pfd, 1, timeout_ms) > 0 }
}

fn read_chunk(
    pipe: &mut impl Read,
    fd: RawFd,
    nonblocking: bool,
    stop: &AtomicBool,
    buf: &mut [u8],
) -> ReadStep {
    loop {
        if stop.load(Ordering::Acquire) {
            return ReadStep::Stopped;
        }
        if !nonblocking && !poll_readable(fd, POLL) {
            continue;
        }
        match pipe.read(buf) {
            Ok(0) => return ReadStep::Eof,
            Ok(read) => return ReadStep::Data(read),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if stop.load(Ordering::Acquire) {
                    return ReadStep::Stopped;
                }
                poll_readable(fd, POLL);
            }
            Err(_) => return ReadStep::Eof,
        }
    }
}

#[derive(Default)]
struct StdoutCapture {
    models: Vec<String>,
}

#[derive(Default)]
struct StderrCapture {
    text: String,
    truncated: bool,
}

/// Drain stdout, parsing complete lines as they arrive into an
/// order-preserving deduped candidate list. Storage stays bounded: only
/// unique models and one line buffer are kept, and draining never stops
/// even once the model cap is reached, until EOF or `stop` is signalled.
fn drain_stdout(
    provider: &ProviderKind,
    mut pipe: ChildStdout,
    stop: &AtomicBool,
) -> StdoutCapture {
    let fd = pipe.as_raw_fd();
    let nonblocking = set_nonblocking(fd);
    let mut models: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut line: Vec<u8> = Vec::new();
    let mut line_dropped = false;
    let mut buf = [0u8; 8192];
    loop {
        match read_chunk(&mut pipe, fd, nonblocking, stop, &mut buf) {
            ReadStep::Eof | ReadStep::Stopped => break,
            ReadStep::Data(read) => {
                for &byte in &buf[..read] {
                    if byte == b'\n' {
                        if !line_dropped {
                            push_line(provider, &line, &mut models, &mut seen);
                        }
                        line.clear();
                        line_dropped = false;
                    } else if !line_dropped {
                        if line.len() >= MAX_LINE_BYTES {
                            line_dropped = true;
                            line.clear();
                        } else {
                            line.push(byte);
                        }
                    }
                }
            }
        }
    }
    if !line_dropped && !line.is_empty() {
        push_line(provider, &line, &mut models, &mut seen);
    }
    StdoutCapture { models }
}

/// Drain stderr into a bounded tail: keep the last [`MAX_STDERR_BYTES`]
/// bytes, noting truncation, while draining until EOF or `stop` is
/// signalled.
fn drain_stderr(mut pipe: ChildStderr, stop: &AtomicBool) -> StderrCapture {
    let fd = pipe.as_raw_fd();
    let nonblocking = set_nonblocking(fd);
    let mut kept: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match read_chunk(&mut pipe, fd, nonblocking, stop, &mut buf) {
            ReadStep::Eof | ReadStep::Stopped => break,
            ReadStep::Data(read) => {
                kept.extend_from_slice(&buf[..read]);
                if kept.len() > MAX_STDERR_BYTES {
                    let excess = kept.len() - MAX_STDERR_BYTES;
                    kept.drain(..excess);
                    truncated = true;
                }
            }
        }
    }
    StderrCapture {
        text: String::from_utf8_lossy(&kept).into_owned(),
        truncated,
    }
}

/// Parse one drained line into the candidate list, preserving first-seen
/// order and dropping duplicates; at the cap, further candidates are
/// ignored but draining continues.
fn push_line(
    provider: &ProviderKind,
    raw: &[u8],
    models: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    if models.len() >= MAX_MODELS {
        return;
    }
    let line = String::from_utf8_lossy(raw);
    let line = line.trim_end();
    let candidate: String = match provider {
        ProviderKind::Gemini => {
            // Model lines read "id (alias)"; headings and indented detail
            // lines carry no alias and describe nothing selectable.
            let Some((id, _)) = line.split_once(" (") else {
                return;
            };
            if line.starts_with(char::is_whitespace) {
                return;
            }
            id.to_owned()
        }
        ProviderKind::Pi => {
            let mut words = line.split_whitespace();
            let (Some(owner), Some(model)) = (words.next(), words.next()) else {
                return;
            };
            if owner == "provider" {
                return;
            }
            format!("{owner}/{model}")
        }
        _ => line
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned(),
    };
    let candidate = candidate.trim();
    if candidate.is_empty() || !seen.insert(candidate.to_owned()) {
        return;
    }
    models.push(candidate.to_owned());
}

/// The durable identity the discovery marker is scoped to: the owning
/// project's canonical state directory when it has one (so
/// `kill_leftovers` for that project reaches it, and another project's
/// processes are never matched), else the global state root.
fn discovery_state_hint(directory: Option<&Path>) -> PathBuf {
    if let Some(directory) = directory.filter(|directory| !directory.as_os_str().is_empty()) {
        let canonical = directory
            .canonicalize()
            .unwrap_or_else(|_| directory.to_owned());
        if let Ok(Some(state)) = crate::lean::paths::find_project_state(&canonical) {
            return state.canonicalize().unwrap_or(state);
        }
        return canonical;
    }
    crate::lean::paths::state_root().unwrap_or_else(|_| PathBuf::from("/"))
}
