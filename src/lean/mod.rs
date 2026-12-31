//! Lean core: native CLI agents working on the project's own files, small
//! rows of state and an event log. `store` owns persistence, `core` coordinates
//! work, and `daemon` serves frontends. For the terminal surfaces, see
//! `docs/grouped-work-tui.md`.

pub mod agent;
pub mod cli;
pub mod code_review;
pub mod code_size;
pub mod content;
mod core;
pub use crate::lean::core::Startup;
pub use crate::lean::core::orchestration::comment_helpers::comment_label;
mod agent_tools;
pub mod build_turn;
pub mod daemon;
pub mod diff;
pub mod doctor;
mod feasibility;
mod first_start;
pub mod git;
pub mod guide;
pub mod interview;
mod launch;
mod local_time;
mod mail;
pub mod mcp;
pub mod names;
pub mod native;
pub mod paths;
#[cfg(test)]
mod plan_tests;
pub mod preferences;
pub(crate) mod process_tree;
mod progress;
pub mod projects;
pub(crate) mod prompt_context;
pub(crate) mod prompts;
#[cfg(test)]
mod reliability_tests;
pub mod risks;
mod rounds;
pub mod scope;
pub mod store;
mod task_failure;
pub mod tasks;
pub mod terminal;
pub mod tui;
pub mod turn_result;

use crate::{
    Error, Result,
    config::{Config, ProfileChain, ResolvedProfile, RoleKind, WorkKind},
    require,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;
use store::{
    Comment, Conversation, Mail, Message, PlanHistory, PlansPage, QueryExt, Store, Task, TurnStatus,
};
use tasks::{Outcome, TaskContract, Verdict, status};

/// A task role address. Bare task IDs are handled by callers that accept them;
/// storage and UI callers must only recognize explicit worker/reviewer roles.
pub(crate) fn task_role(key: &str) -> Option<(&str, bool)> {
    key.strip_prefix("reviewer:")
        .map(|id| (id, true))
        .or_else(|| key.strip_prefix("worker:").map(|id| (id, false)))
}

pub(crate) fn same_task_agent(role: &str, key: &str) -> bool {
    role == key
        || task_role(key)
            .zip(task_role(role))
            .is_some_and(|((_, wanted), (_, stored))| wanted == stored)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: String,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub project: String,
    pub created_ms: i64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_error: Option<String>,
    pub active_plan: Option<String>,
    pub tasks_total: usize,
    pub tasks_done: usize,
    pub revision_token: String,
}

/// Why a conversation needs the user's attention. Decisions name the
/// decision a frontend can act on; stops name work that ended without a
/// successor. Serialized snake_case, matching the other wire enums.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    Approval,
    UserDecision,
    InterviewQuestion,
    ScopeConfirmation,
    /// A task agent's question the orchestrator deferred to the user.
    AgentQuestion,
    SessionCompletion,
    TaskStop,
    SessionStop,
}

/// One actionable decision or stopped occurrence in a daemon-wide snapshot.
/// `identity` is stable across repeated reads of the same occurrence;
/// `arrival_seq` is the event sequence at which it first became actionable
/// (escalation re-stamps approvals), and `created_ms` is that event's time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionItem {
    pub conversation: String,
    /// The conversation's recorded owning project/worktree path, not the
    /// daemon's launch worktree.
    pub project: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub kind: AttentionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    pub identity: String,
    pub arrival_seq: u64,
    pub created_ms: i64,
    pub title: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl AttentionItem {
    pub(in crate::lean) fn arrival_order(&self) -> (u64, &str, &str) {
        (self.arrival_seq, &self.conversation, &self.identity)
    }
}

/// A conversation whose records could not be read; the snapshot holds none
/// of its items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttentionFailure {
    pub conversation: String,
    pub project: String,
    /// Absent when the label itself could not be read.
    pub label: Option<String>,
    pub error: String,
}

/// A read-only snapshot of every conversation the daemon serves. `watermark`
/// is the daemon-wide event high-water sequence from the same read view as
/// `items`, so a caller can reconcile against later events. It is `complete`
/// unless `failures` names conversations it had to leave out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionSnapshot {
    pub items: Vec<AttentionItem>,
    pub watermark: u64,
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<AttentionFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    IntegrateWithConsent,
    KeepOnBranch,
    ReviewManualSnapshot,
    RetryWithGuidance,
    RestartAgent,
    CancelTask,
}

/// What the user asks to be done with a task of the plan. The user says it in
/// words; the planner turns it into contracts, ids and dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskChange {
    Edit,
    Add,
    Split,
    Retire,
}

impl TaskChange {
    /// Why a finished task does not change: its result is in the plan already.
    fn locked(task: &str) -> String {
        format!("{task} is finished, so it is locked")
    }

    /// The change in the words the planner reads.
    fn request(self, task: Option<&str>) -> &'static str {
        match (self, task) {
            (Self::Edit, _) => "edit this task",
            (Self::Add, Some(_)) => "add a task that depends on this one",
            (Self::Add, None) => "add a task",
            (Self::Split, _) => "split this task into several",
            (Self::Retire, _) => "remove this task",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRecoveryRequest {
    pub conversation: String,
    pub plan: String,
    pub task: String,
    pub action: RecoveryAction,
    #[serde(default)]
    pub consent_files: Option<Vec<String>>,
    pub freshness_token: String,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecoveryResponse {
    pub task: String,
    pub status: String,
    pub round: u32,
    pub integrated_files: Vec<String>,
    pub preserved_branch: Option<String>,
    pub new_freshness_token: String,
    pub notice: String,
}

/// Digest of normalized task metadata for change detection. The stored plan
/// revision is a separate monotonic counter, not a metadata fingerprint.
pub fn task_state_digest(tasks: &[Task]) -> String {
    let mut data = String::new();
    for task in tasks {
        data.push_str(&task.id);
        data.push('\0');
        data.push_str(&task.plan_id);
        data.push('\0');
        data.push_str(&task.status);
        data.push('\0');
        data.push_str(&task.input_generation.to_string());
        data.push_str(&task.round.to_string());
        data.push('\0');
        data.push_str(&task.spec.to_string());
        data.push('\n');
    }
    if data.is_empty() {
        crate::hash("empty-plan".as_bytes())
    } else {
        crate::hash(data.as_bytes())
    }
}

/// Optimistic-concurrency token for the reviewed commit range.
pub fn diff_revision_token(
    conversation: &str,
    plan: &str,
    id: &str,
    base: &str,
    head: Option<&str>,
) -> String {
    crate::hash(format!("{conversation}\0{plan}\0{id}\0{base}\0{:?}", head).as_bytes())
}

const ORCHESTRATOR: &str = "orchestrator";
/// Historical role retained when reading conversations created before session unification.
pub const COMMENT_ORCHESTRATOR: &str = "comment-orchestrator";
/// Drafts and corrects plans; its own native CLI session and execution profile.
pub const PLANNER: &str = "planner";
/// Author of the orchestrator's request that the planner redraft the plan.
pub const REPLAN: &str = "replan-request";
const REPLAN_RESUME_CONDITION: &str =
    "new user input, changed requirements, or concrete new evidence resolving this blocker";
const REVISION_REVIEWER: &str = "revision-reviewer";
const PLANNER_DECISION_PREFIX: &str = "planner-decision-";
/// A planner blocker that requires orchestration or a user decision.
const PLANNER_BLOCKER: &str = "planner-blocker";
const PLANNER_DRAFT: &str = "planner-draft";
/// The authors of answers; every other message asks something.
const ANSWER_AUTHORS: [&str; 4] = [ORCHESTRATOR, PLANNER, PLANNER_DRAFT, PLANNER_BLOCKER];
/// The sessions that answer the user's messages, in the order they are asked.
pub const ORCHESTRATION_ROLES: [&str; 3] = [ORCHESTRATOR, COMMENT_ORCHESTRATOR, PLANNER];
const RUNTIME: &str = "runtime";
const ORCHESTRATOR_EVENT: &str = "orchestrator-event";
/// Author of a code review's findings, and how its message starts.
const CODE_REVIEW: &str = "code-review";
const CODE_REVIEW_PREFIX: &str = "[code review";
/// Largest patch the diff view gets.
const DIFF_LIMIT: usize = 2 * 1024 * 1024;
/// How a comment's message starts, before its id.
pub const COMMENT_PREFIX: &str = "[user comment #";
/// Checks each plan before the user sees it.
const PLAN_REVIEWER: &str = "plan-reviewer";
const PLAN_LINT: &str = "plan-lint";
/// Events after which an earlier cleanup notice no longer describes the session.
const CLEANUP_NOTICE_ENDS: [&str; 3] = ["workflow", "plan_proposed", "session_completed"];
/// Checks, after a plan ran, that the user's request was fully delivered.
const AUDITOR: &str = "auditor";

pub struct Core {
    pub store: Store,
    pub(crate) native: native::Registry,
    pub(crate) weak: std::sync::OnceLock<std::sync::Weak<Core>>,
    /// One process owns a state directory at a time.
    state_lock: std::fs::File,
    /// When this process took the state directory; a session last used
    /// before it may hold instructions of an older build.
    opened_ms: i64,
    block_clock: OnceLock<Box<dyn Fn() -> i64 + Send + Sync>>,
    config: core::state::ConfigState,
    /// Private state directory; session and writer worktrees live under it.
    state: PathBuf,
    runtime_activation_lock: Mutex<()>,
    runtime_activation_cancels: Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>,
    execution: Arc<core::execution::Execution>,
    activity: core::state::Activity,
    revisions: core::state::RevisionState,
    changes: core::task::changes::ChangeStats,
    worktrees: core::state::WorktreeState,
    locks: core::state::Locks,
    /// The review scope each frontend was last shown.
    previews: code_review::Previews,
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.native.shutdown();
    }
}

fn record_message_and_wake(
    core: &Arc<Core>,
    conversation: &str,
    text: &str,
    images: &[PathBuf],
    before_wake: impl FnOnce() -> Result<()>,
) -> Result<Message> {
    // Reserve the conversation against deletion and runtime handoff while Git
    // prepares its branch, without holding the shared lifecycle fence.
    let operation = core.operation(conversation)?;
    let message = {
        let _lifecycle = core.locks.lifecycle();
        core.require_accepting()?;
        core.store.conversation(conversation)?;
        if images.is_empty() {
            core.store.add_message(conversation, "user", text)?
        } else {
            core.store
                .add_message_with_images(conversation, "user", text, images)?
        }
    };
    before_wake()?;
    let _lifecycle = core.locks.lifecycle();
    require(
        !operation.cancel.load(Ordering::SeqCst),
        "message wake cancelled",
    )?;
    wake_locked(core, conversation, &AtomicBool::new(false));
    Ok(message)
}

fn wake_locked(core: &Arc<Core>, conversation: &str, cancelled: &AtomicBool) {
    if daemon::activation::pending(core)
        || core.state.join("stopped").exists()
        || core.activity.lock_finishing().contains_key(conversation)
        || core.recovered_park_holds_orchestration(conversation)
    {
        return;
    }
    let Some(cancel) = core.activity.start_orchestrator(conversation) else {
        return;
    };
    if cancelled.load(Ordering::SeqCst) {
        core.stop_orchestrator(conversation);
        return;
    }
    let core = core.clone();
    let conversation = conversation.to_owned();
    thread::spawn(move || {
        git::cancelled_by(&cancel, || core.orchestrate(&conversation, &cancel));
    });
}

/// Who runs a turn, where, and with what access.
struct PlanProposal<'a> {
    keep: &'a [String],
    scope: Option<&'a str>,
    config: &'a Config,
    specs: &'a [TaskContract],
}

/// Who runs a turn, where the role alone does not say how to go on with its
/// result: repair and manual review reuse the task's worker and reviewer roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::lean) enum TurnCaller {
    Role,
    IntegrationRepair,
    ManualReview,
}

#[derive(Clone, Debug)]
enum SessionPolicy {
    Role,
    /// A complete local contract is supplied; no prior provider context is inherited.
    Independent,
    TaskRound {
        task: String,
        round: u32,
    },
}

struct TurnSetup<'a> {
    session_policy: SessionPolicy,
    conversation: &'a str,
    plan_id: Option<String>,
    role: String,
    profile: Result<ProfileChain>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,
    upto_message: u64,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
    /// Input generation of the selection pinned before reviewer launch.
    review_generation: Option<i64>,
}

impl<'a> TurnSetup<'a> {
    fn new(
        session_policy: SessionPolicy,
        conversation: &'a str,
        role: String,
        profile: Result<ProfileChain>,
        cwd: PathBuf,
    ) -> Self {
        Self {
            session_policy,
            conversation,
            plan_id: None,
            role,
            profile,
            cwd,
            add_dirs: Vec::new(),
            upto_message: 0,
            recovery_origin: None,
            assignment: None,
            review_generation: None,
        }
    }

    /// The caller chooses the round. A worker can start the next round before
    /// the task snapshot reflects it.
    fn for_round(
        conversation: &'a str,
        task: &Task,
        round: u32,
        role: String,
        profile: Result<ProfileChain>,
        cwd: PathBuf,
    ) -> Self {
        let policy = SessionPolicy::TaskRound {
            task: task.id.clone(),
            round,
        };
        Self {
            plan_id: Some(task.plan_id.clone()),
            ..Self::new(policy, conversation, role, profile, cwd)
        }
    }
}
