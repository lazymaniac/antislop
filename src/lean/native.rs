//! Daemon-owned interactive agent sessions. Every agent is the provider's own
//! CLI running in a terminal the daemon owns; people attach to that terminal
//! and use the CLI as usual. The runtime types each turn's prompt into it and
//! hears the answer back through one channel only: the result tools of the
//! session's MCP gateway (`mcp.rs`).
use super::terminal::{self, State};
use super::{COMMENT_ORCHESTRATOR, Core, ORCHESTRATOR, PLANNER, agent, launch, mcp, store};
use crate::lean::prompts;
use crate::{Error, Result, invalid, require};
use rusqlite::OptionalExtension;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub(crate) mod approvals;
pub(crate) mod blocks;
mod discovery;
mod doing;
mod readiness;
mod registry;
pub(crate) mod reset_time;
mod startup;
mod stops;
pub(in crate::lean) mod transport;
pub(in crate::lean) use discovery::TurnDirectory;
pub use doing::Doing;
pub(crate) use stops::StopCause;
pub(crate) mod session;
use session::kept::Kept;

/// Adapts fixture scripts to the interactive CLI protocol in tests.
#[cfg(test)]
pub(crate) mod fixture {
    include!("../../tests/support/fixture_cli.rs");
}

pub(crate) const EXECUTION_FAILED: &str = "native backend execution failed: ";
/// A session nobody uses or looks at is released; it resumes on demand.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// How long the CLI must stay silent before a prompt is typed, once it has
/// connected to the gateway: it may still be drawing its interface.
const SETTLE: Duration = Duration::from_millis(400);
/// UI animation must not block a CLI whose MCP tools are already available.
const SETTLE_LIMIT: Duration = Duration::from_secs(2);
pub(crate) const SCREEN_LINES: usize = 12;
/// A dialog can be taller than the lines shown in a failure.
pub(crate) const APPROVAL_LINES: usize = 40;
/// How far up the screen the last tool line is looked for.
const DOING_LINES: usize = 40;
const LOOKUP_INTERVAL: Duration = Duration::from_secs(10);
/// For how long nothing new has to come from an agent before it is reported.
const QUIET_MS: i64 = 60_000;

/// What the screens of the executing roles of a conversation tell.
#[derive(Debug, Default)]
pub(crate) struct Activity {
    pub(crate) doing: HashMap<String, Doing>,
    /// Since when a role shows nothing new, in milliseconds of the epoch.
    pub(crate) quiet_since: HashMap<String, i64>,
}

#[derive(Default)]
pub struct Registry {
    sessions: Mutex<HashMap<(String, String), Arc<Session>>>,
    generation: AtomicU64,
    serial_launch: Mutex<()>,
    /// Replaces `LOOKUP_INTERVAL`, so a test need not wait through it.
    lookup_interval: OnceLock<Duration>,
    pub(crate) park: ParkOverrides,
}

/// What a test replaces in the park loop; production leaves all unset, so
/// overrides never reach another registry.
#[derive(Default)]
pub(crate) struct ParkOverrides {
    pub(crate) timing: Mutex<Option<reset_time::ParkTiming>>,
    /// Added to the wall clock the park loop compares reset times with.
    pub(crate) skew_ms: AtomicI64,
    pub(crate) codex_home: Mutex<Option<PathBuf>>,
}

impl Registry {
    pub(in crate::lean) fn park_timing(&self) -> reset_time::ParkTiming {
        self.park
            .timing
            .lock()
            .ok()
            .and_then(|timing| *timing)
            .unwrap_or_else(reset_time::ParkTiming::from_env)
    }

    pub(in crate::lean) fn park_now_ms(&self) -> i64 {
        store::now_ms() + self.park.skew_ms.load(Ordering::SeqCst)
    }

    /// The Codex session whose rollout holds `turn`'s prompt, when exactly one.
    pub(in crate::lean) fn codex_rollout(
        &self,
        ran_in: TurnDirectory<'_>,
        turn: &str,
        since_ms: i64,
    ) -> Option<String> {
        discovery::codex_session(&self.codex_home()?, ran_in, turn, since_ms, &self.claimed())
    }

    /// Where Codex keeps the sessions its CLI writes.
    fn codex_home(&self) -> Option<PathBuf> {
        let set = self.park.codex_home.lock().ok()?.clone();
        set.or_else(|| std::env::var_os("CODEX_HOME").map(Into::into))
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".codex")))
    }
}

/// The typed result of a liveness/startup observation.  `Parked` is not an
/// error and must not cause registry replacement or a generic startup retry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Alive {
    Ready,
    Parked(agent::ParkedBlock),
}

struct Prompted {
    /// The terminal's lines before the prompt, each with its count.
    lines: HashMap<String, usize>,
    /// The unrecognised error that ends the output, and since when.
    unrecognised: Option<(String, Instant)>,
    /// The last look for that error.
    looked: Kept<Option<String>>,
}

pub struct Session {
    conversation: String,
    core: Weak<Core>,
    pub(crate) spec: agent::Spec,
    signature: String,
    /// Whether the CLI was launched with `submit_reframing` listed.
    reframing: bool,
    gateway: mcp::Gateway,
    pi: Option<launch::providers::pi::PiLaunchState>,
    pub(crate) terminal: Mutex<terminal::Session>,
    screen: Arc<Mutex<State>>,
    /// The CLI's own session identifier, once known.
    identity: Mutex<Option<String>>,
    /// The identity allocated at launch. Until a prompt was typed it names no
    /// conversation the provider could resume.
    launch_identity: Option<String>,
    started_ms: i64,
    stop: AtomicBool,
    executing: AtomicBool,
    /// When its screen last showed something new in the current turn.
    pulse: Arc<Mutex<doing::Pulse>>,
    primed: AtomicBool,
    /// Completed Pi turn whose idle state must be confirmed before another prompt.
    finished_pi_turn: Mutex<Option<String>>,
    /// The CLI died or never connected before any prompt was typed into it,
    /// so the turn did nothing and can be started again without loss.
    startup_failed: AtomicBool,
    /// The last turn parked on a fresh provider limit; the CLI is still
    /// live, but steering is withheld until a turn completes again.
    parked: AtomicBool,
    /// Its turn is suspended on a provider limit.
    dormant: AtomicBool,
    /// Recheck conversation pause right before typing a waking turn's prompt.
    hold_on_pause: AtomicBool,
    /// Names this process in the launch records of the turns it serves.
    invocation: String,
    /// Origin and attempt of the next prompt, when the caller's durable
    /// record decides them.
    next_submission: Mutex<Option<(agent::PromptOrigin, u32)>>,
    /// Stop lines the terminal held when the current prompt was typed; `None`
    /// until one was. Only output beyond them stops the turn.
    stop_baseline: Mutex<Option<stops::StopLines>>,
    /// Block detection is on; see `set_fallback_available`.
    fallback_available: AtomicBool,
    /// Why the provider blocked the last run, until it is taken.
    block: Mutex<Option<blocks::ProviderBlock>>,
    /// What is known since the current run typed its prompt; kept only while
    /// block detection is on.
    prompted: Mutex<Option<Prompted>>,
    /// The terminal's rows as last read.
    kept_rows: Mutex<Kept<String>>,
    /// Startup history/refusal classification, used until the first prompt.
    startup: Mutex<startup::StartupTracker>,
    /// The limit that parked the current turn.
    limit_block: Mutex<Option<agent::ParkedBlock>>,
    /// Whether a run already returned that limit to its caller.
    limit_reported: AtomicBool,
    /// Current prompt transport record and its durable caller hook.
    submission: Arc<Mutex<transport::SubmissionTracker>>,
    durable_submit_hook: Mutex<Option<Arc<transport::DurableSubmitHook>>>,
    touched: Mutex<Instant>,
    approver: Mutex<Option<Arc<approvals::Approver>>>,
}

/// The scope of one profile's session in the role's current phase.
pub(in crate::lean) fn role_session_scope(
    core: &Core,
    conversation: &str,
    role: &str,
    profile: &str,
) -> String {
    // The profile too: two profiles may launch the same command, and a CLI
    // that names no session would then be kept for the other one.
    format!("{}:{profile}", role_phase_scope(core, conversation, role))
}

/// The per-phase session scope: a CLI fetches its tool list once at launch,
/// so the interview, execution, and post-completion phases (and a Planner's
/// revision of an accepted or running plan) run in separate sessions that see
/// exactly the tools their phase accepts.
pub(in crate::lean) fn role_phase_scope(core: &Core, conversation: &str, role: &str) -> String {
    if matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        let completed = core.store.has_finished_goal(conversation).unwrap_or(false);
        if core
            .store
            .find_workflow(conversation)
            .is_ok_and(|workflow| workflow.is_some_and(|workflow| workflow.interviewing()))
        {
            return interview_scope(core, conversation, completed);
        }
        if completed {
            return "phase:session-actions".into();
        }
    }
    if role == PLANNER && core.revisions.view(conversation).is_some() {
        if core.activity.plan_running(conversation) {
            return "phase:revision-running".into();
        }
        return "phase:revision".into();
    }
    String::new()
}

/// A CLI lists its tools once, so each set of interview tools has a session
/// of its own.
fn interview_scope(core: &Core, conversation: &str, completed: bool) -> String {
    // The interview of a finished session also merges its branch.
    let mut scope = String::from(if completed {
        "phase:interview-finished"
    } else {
        "phase:interview"
    });
    if core.offers_review_screen(conversation).unwrap_or(false) {
        scope.push_str(":code-review");
    }
    scope
}

/// What is typed into the CLI: the prompt and how to hand the answer back.
/// The footer already carries the server, the turn and the result tools; the
/// shape of the result for the agent's role is the tool's own schema.
fn turn_text(prompt: &str, result_instructions: &str) -> String {
    format!(
        prompts::template!(TURN_TEXT),
        prompt = prompt,
        result_instructions = result_instructions
    )
}

/// The steering screen: only the raw user message is untrusted reference
/// data; the runtime directive with the open turn stays outside the block.
pub(crate) fn steering_prompt(turn: &str, message: &str) -> String {
    let mut context = crate::lean::prompt_context::PromptContext::default();
    let directive = format!(prompts::template!(STEER_DIRECTIVE), turn = turn);
    let body = format!(
        "{}{}",
        crate::lean::prompt_context::untrusted("User steering message", message),
        directive
    );
    context.section("Steering", body);
    context.render()
}

/// The task and round a turn belonged to, for a task's workers and reviewers.
fn turn_scope(core: &Core, turn: &str) -> Result<Option<(String, u32)>> {
    let row = core
        .store
        .db()
        .query_row(
            "SELECT task_id,round FROM turn_scopes WHERE turn_id=?1",
            [turn],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<u32>>(1)?,
                ))
            },
        )
        .optional()?;
    Ok(row.and_then(|(task, round)| task.zip(round)))
}

/// After a crash: ends CLIs an earlier daemon left running.
pub(crate) fn recover(store: &store::Store, state: &Path) -> Result<()> {
    store.db().execute_batch(
        "CREATE TABLE IF NOT EXISTS native_processes(
        pid INTEGER PRIMARY KEY,started_ms INTEGER NOT NULL,provider TEXT NOT NULL)",
    )?;
    let rows = {
        let db = store.db();
        let mut query = db.prepare("SELECT pid,started_ms,provider FROM native_processes")?;
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for (pid, started, provider) in rows {
        // Pi may be a fork/wait or exec wrapper. Its runtime ownership marker
        // below is authoritative; a command substring such as "pi" is not.
        if provider != "pi" {
            agent::reap(pid, started, &provider);
        }
        store
            .db()
            .execute("DELETE FROM native_processes WHERE pid=?1", [pid])?;
    }
    super::process_tree::kill_leftovers(state);
    Ok(())
}

#[cfg(test)]
#[path = "native/tests.rs"]
mod tests;
