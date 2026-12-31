//! The daemon owns a project's `Core`, so work goes on after a frontend
//! detaches. A Unix connection can carry sequential request/reply exchanges.
//! The shared transport sends small JSON messages as lines and chunks large
//! messages into ordered frames. `events` long-polls for newly recorded events.

use super::paths::moved;
use super::{Core, QueryExt};
use crate::{Error, Result, config::Settings, require};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::DirBuilder;
use std::io::{BufReader, ErrorKind};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(in crate::lean) mod activation;
mod client;
pub use client::Client;

/// How a refused deletion starts when it would lose work.
pub(in crate::lean) const UNSAVED_WORK: &str = "work of this session is saved nowhere else";
mod dispatch;
mod lease;
mod lifecycle;
pub(in crate::lean) mod lock_record;
mod protocol;
#[cfg(test)]
mod state_subdirectory_tests;

/// Creates `path` if needed and insists it is a real directory private to
/// the current user.
pub fn private_directory(path: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if !path.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    check_private_directory(path)
}

pub(in crate::lean) fn check_private_directory(path: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let metadata = std::fs::symlink_metadata(path)?;
    // SAFETY: geteuid has no arguments or failure modes.
    let uid = unsafe { libc::geteuid() };
    require(
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == uid
            && metadata.permissions().mode() & 0o077 == 0,
        &format!(
            "{} must be a directory owned by the current user with mode 0700",
            path.display()
        ),
    )
}

pub(in crate::lean) fn state_subdirectory(state: &Path, relative: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let mut path = state.to_path_buf();
    for component in relative.components() {
        path.push(component);
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(_) if !state.is_dir() => return Err(moved(state)),
            Err(error) => return Err(error.into()),
        }
        check_private_directory(&path)?;
    }
    Ok(path)
}

/// The pid recorded by the process holding `<state>/core.lock`, if any.
pub fn state_lock_owner(state: &Path) -> Option<u32> {
    std::fs::read_to_string(state.join("core.lock"))
        .ok()?
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Identifies a build of the executable: path, size and modification time.
pub fn build_identity(executable: &Path) -> Result<String> {
    let path = executable.canonicalize()?;
    let metadata = std::fs::metadata(&path)?;
    let modified = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Ok(crate::hash(format!(
        "{}\0{}\0{modified}",
        path.display(),
        metadata.len()
    )))
}

const PROTOCOL_VERSION: u32 = 6;

pub(crate) use protocol::RequestEnvelope;

// The local protocol module owns the envelope, operation declaration, grouped
// application requests and flat serde wire model. Lifecycle validates the protocol
// version; dispatch and leases consume the grouped requests.
pub use protocol::{
    CompletionActionReceipt, ControlRequest, ConversationRequest, HistoryRequest, Request,
    SessionActionKind, SessionActionResult, SessionRequest, TerminalRequest,
};

#[derive(Debug, Serialize, Deserialize)]
struct Response {
    data: Option<Value>,
    error: Option<String>,
}

/// Longest a single `events` call waits for something new.
const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// Events per reply, and their combined size, so replies stay small.
const EVENTS_PER_REPLY: usize = 500;
const REPLY_BYTES: usize = 1024 * 1024;

/// How many of the (non-empty, ordered) events fit one reply: payload
/// bytes add up until `reply_bytes` is crossed, but the first event is
/// always taken whole — even one oversized historical event must not
/// stall the cursor, so a reply's size has no strict ceiling deducible
/// from `reply_bytes` alone; the cursor, not the size, bounds a reply.
/// Everything left over waits for the next poll, which the returned
/// `next_after`/`has_more` invite.
pub fn reply_event_count(events: &[super::store::Event], reply_bytes: usize) -> usize {
    let mut bytes = 0;
    let mut taken = 0;
    for event in events {
        bytes += event.payload.to_string().len();
        if taken > 0 && bytes > reply_bytes {
            break;
        }
        taken += 1;
    }
    taken
}

/// `<state>/core.sock`, or, when that path is too long for a Unix socket, a
/// short one named after the state directory in a private directory in /tmp.
pub fn socket(state: &Path) -> PathBuf {
    let socket = state.join("core.sock");
    if socket.as_os_str().len() < 100 {
        return socket;
    }
    // SAFETY: geteuid has no arguments or failure modes.
    let user = unsafe { libc::geteuid() };
    let hash = crate::hash(state.to_string_lossy().as_bytes());
    PathBuf::from(format!("/tmp/antislop-{user}")).join(format!("{}.sock", &hash[..16]))
}

pub fn serve(project: &Path, config_path: &Path, state: &Path) -> Result<()> {
    lifecycle::serve(project, config_path, state)
}

/// Capabilities are also safe to probe on builds predating internal commands.
pub fn version_info() -> Value {
    json!({"name":"antislop","version":env!("CARGO_PKG_VERSION"),
        "build":build(),"protocol":PROTOCOL_VERSION,
        "capabilities":["runtime_preflight","runtime_activation_async_v1","completion_action_receipts_v1","code_review_v1","review_suggestions_v1"]})
}

pub fn runtime_preflight(project: &Path, config: &Path, state: &Path) -> Result<Value> {
    activation::preflight(project, config, state)
}

fn handle(
    core: &Arc<Core>,
    project: &Path,
    config: &Path,
    request: Request,
    frontend: Option<(&str, &lease::Leases)>,
) -> Result<Value> {
    dispatch::handle(core, project, config, request, frontend)
}

fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos() as u64)
}

fn build() -> &'static str {
    static BUILD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| {
        std::env::current_exe()
            .and_then(|exe| build_identity(&exe).map_err(std::io::Error::other))
            .unwrap_or_default()
    })
}
