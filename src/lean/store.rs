//! Small rows, each written on its own, plus an append-only event log. Nothing
//! here grows with the size of the project the agents work on.

#[path = "plan_revision.rs"]
mod plan_revision;
pub(in crate::lean) use plan_revision::RevisionLease;
pub use plan_revision::{FindingAction, FindingDestination, PlanRevision};
#[path = "history.rs"]
mod history;
#[path = "run_context.rs"]
mod run_context;
#[path = "workflow.rs"]
mod workflow;
pub use history::{AgentMessage, ContentOwner, Delivery, HistoryScope};
pub use run_context::RunContext;
pub use workflow::{InterviewReframingRecord, Workflow};

use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

#[path = "store/agent_exchange.rs"]
mod agent_exchange;
#[path = "store/artifacts.rs"]
mod artifacts;
#[path = "store/attention.rs"]
mod attention;
#[path = "store/result_documents.rs"]
mod result_documents;
pub use result_documents::ResultDocument;
#[path = "store/checkpoints.rs"]
mod checkpoints;
#[path = "store/code_reviews.rs"]
mod code_reviews;
pub use code_reviews::*;
#[path = "store/continuations.rs"]
mod continuations;
#[path = "store/dependency_results.rs"]
pub(in crate::lean) mod dependency_results;
#[path = "store/evidence.rs"]
mod evidence;
pub(in crate::lean) use artifacts::ArtifactReceipt;
pub(in crate::lean) use evidence::{EvidenceReference, MAX_RESULT_EVIDENCE};
#[path = "store/answer_waits.rs"]
mod answer_waits;
#[path = "store/plan_reviews.rs"]
mod plan_reviews;
#[path = "store/provider_blocks.rs"]
pub(in crate::lean) mod provider_blocks;
#[path = "store/review_dispositions.rs"]
pub(super) mod review_dispositions;
#[path = "store/revision_jobs.rs"]
mod revision_jobs;
#[path = "store/runtime_moves.rs"]
pub(in crate::lean) mod runtime_moves;
#[path = "store/runtime_names.rs"]
pub(in crate::lean) mod runtime_names;
#[path = "store/task_progress.rs"]
mod task_progress;

pub struct Store {
    connection: Mutex<Connection>,
    pub(in crate::lean) content: super::content::Content,
    // Serializes file-backed message writes through their SQLite commit with
    // session deletion's reference scan and file cleanup.
    pub(in crate::lean) content_write: Mutex<()>,
    // Serializes idempotent requests so a concurrent retry waits for the
    // first attempt's recorded result.
    operations: Mutex<()>,
    prune_blocked: AtomicBool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub project: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub seq: u64,
    pub author: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: String,
    pub role: String,
    pub status: TurnStatus,
    pub session_id: Option<String>,
    pub error: Option<String>,
    /// The last user message this turn answers.
    pub upto_message: u64,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub recovery_origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowAssignment {
    pub owner_kind: String,
    pub owner_id: String,
    #[serde(default)]
    pub payload: Option<String>,
    #[serde(default)]
    pub request_key: Option<String>,
    #[serde(default)]
    pub binding: Option<String>,
}

impl WorkflowAssignment {
    pub(in crate::lean) fn for_task(owner_kind: &str, task: &str) -> Self {
        Self {
            owner_kind: owner_kind.into(),
            owner_id: task.into(),
            payload: None,
            request_key: None,
            binding: None,
        }
    }
}

/// One normalized mailbox address with pending mail and its owning task, if any.
pub struct MailTarget {
    pub role: String,
    pub newest: u64,
    pub task_id: Option<String>,
    pub plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub turn_id: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    pub kind: String,
    pub payload: Value,
    /// When it was recorded; 0 for events from before schema 2.
    pub created_ms: i64,
}

/// A message to one agent, delivered into its next turn. `sender` and
/// `recipient` are display names (`user`, `orchestrator`, a task id such as
/// `t2`); `role` is the recipient's session role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mail {
    pub id: u64,
    pub sender: String,
    pub recipient: String,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub created_ms: i64,
    #[serde(default)]
    pub delivered_turn: Option<String>,
    #[serde(default)]
    pub delivered_ms: Option<i64>,
    #[serde(default = "default_mail_state")]
    pub state: String,
}

fn default_mail_state() -> String {
    "queued".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub turn_id: String,
    #[serde(default)]
    pub plan_id: Option<String>,
    pub role: String,
    pub provider: String,
    pub session_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub upto_message: u64,
    pub started_ms: i64,
    pub finished_ms: Option<i64>,
    pub pid: Option<u32>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub switched_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanAgentInfo {
    pub role: String,
    pub provider: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub task_label: Option<String>,
    pub turns_count: usize,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskReportInfo {
    pub task_id: String,
    pub task_label: String,
    pub round: u32,
    pub report: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskVerdictInfo {
    pub task_id: String,
    pub task_label: String,
    pub round: u32,
    pub verdict: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanHistory {
    pub scope_id: Option<String>,
    pub id: String,
    pub conversation_id: String,
    pub created_ms: i64,
    pub status: String,
    pub is_active: bool,
    pub tasks: Vec<Task>,
    pub agents: Vec<PlanAgentInfo>,
    pub turns: Vec<SessionInfo>,
    pub reports: Vec<TaskReportInfo>,
    pub verdicts: Vec<TaskVerdictInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlansPage {
    pub plans: Vec<PlanHistory>,
    pub offset: usize,
    pub limit: usize,
    pub total: usize,
    pub has_more: bool,
    pub active_plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub events: Vec<Event>,
    pub after: u64,
    pub next_after: Option<u64>,
    pub has_more: bool,
    pub total: usize,
    pub oldest_seq: u64,
    pub latest_seq: u64,
    pub history_unavailable: bool,
}

/// The user's comment on one element of the team panel or of a diff.
/// `target` is the element's key (`worker:t2`, `diff:t2:src/a.rs:14`), `label`
/// how the orchestrator reads it, `plan_id` the plan it was made on (a later
/// plan makes it stale), `message` the conversation message that carried it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub plan_id: Option<String>,
    pub target: String,
    pub label: String,
    pub text: String,
    /// `open`, `resolved` or `deleted`.
    pub status: String,
    pub message: u64,
}

/// One task of a plan. `spec` is what the orchestrator asked for; `report`
/// is the worker's latest answer and `verdict` its reviewer's latest one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    #[serde(default)]
    pub input_generation: i64,
    pub id: String,
    pub plan_id: String,
    #[serde(skip)]
    pub checkout: String,
    pub spec: Value,
    pub status: String,
    pub round: u32,
    pub report: Option<String>,
    pub verdict: Option<Value>,
    /// A writer's starting commit and its latest squashed result.
    pub base: Option<String>,
    pub result: Option<String>,
    /// The compact feedback a card shows for the current round: a bounded
    /// effect summary, coverage of the real obligations, and one unambiguous
    /// integration outcome. `None` until a round produces any of it; a new
    /// round or retry clears it, so a card never shows an earlier round's data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness_token: Option<String>,
    /// What the reviewer has settled so far in the current round, one entry
    /// per check (`id`, `state`, `status`, `note`). Filled when a task is
    /// read for a frontend, never stored on the task row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Value>,
    /// Ordered obligation/selected-risk projection (`id`, `text`) for the
    /// task's input generation, alongside `checks` and `verdict`. Filled
    /// when a task is read for a frontend, never stored on the task row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligations: Option<Value>,
}

impl Task {
    pub(in crate::lean) fn remove_feedback(&mut self, key: &str) {
        if let Some(fields) = self.feedback.as_mut().and_then(Value::as_object_mut) {
            fields.remove(key);
        }
    }

    pub(in crate::lean) fn current_reason(&self) -> Option<&str> {
        self.feedback
            .as_ref()
            .and_then(|feedback| {
                feedback
                    .get("current_reason")
                    .or_else(|| feedback.get("reason"))
            })
            .and_then(Value::as_str)
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// The layout of `core.db` this build writes (`PRAGMA user_version`).
/// Incompatible databases are never modified or migrated.
const SCHEMA: u32 = 17;

#[path = "store/approvals.rs"]
mod approvals;
#[path = "store/operations.rs"]
mod operations;
#[path = "store/parked_turns.rs"]
pub(in crate::lean) mod parked_turns;
#[path = "store/pauses.rs"]
mod pauses;
pub(in crate::lean) use approvals::{
    AUTOMATIC, AUTONOMOUS, ApprovalRequest, TeamGuidance, TeamOrigin,
};
#[path = "store/comment_mail_state.rs"]
mod comment_mail_state;
#[path = "store/comments_and_mail.rs"]
mod comments_and_mail;
pub(in crate::lean) use comments_and_mail::CommentAnchor;
#[path = "store/history_queries.rs"]
mod history_queries;
#[path = "store/mail_and_events.rs"]
mod mail_and_events;
#[path = "store/plan_report_handoff.rs"]
mod plan_report_handoff;
pub(in crate::lean) use plan_report_handoff::{PlanReportHandoff, ReplanReferences};
#[path = "store/messages_and_turns.rs"]
mod messages_and_turns;
#[path = "store/review_risks.rs"]
mod review_risks;
pub use review_risks::{
    ReviewRiskBinding, ReviewRiskSelection, ReviewTurnOrigin, ReviewTurnRequest,
};
#[path = "store/plan_history.rs"]
mod plan_history;
#[path = "store/retained_history.rs"]
mod retained_history;
#[cfg(test)]
pub(in crate::lean) use retained_history::RETAINED_HISTORY_BYTES;
pub(in crate::lean) use retained_history::RetainedHistory;
#[path = "store/plan_tasks.rs"]
mod plan_tasks;
pub(in crate::lean) use plan_tasks::ChangeBasis;
#[path = "store/sessions_and_plans.rs"]
mod sessions_and_plans;
pub use sessions_and_plans::InterruptionClaim;
use sessions_and_plans::turn_interrupted;
pub(in crate::lean) use sessions_and_plans::{CommittedReply, RepairRecovery, TaskTurnResult};
#[path = "store/setup_and_conversations.rs"]
mod setup_and_conversations;
#[path = "store/turn_results.rs"]
mod turn_results;
#[path = "store/turn_status.rs"]
mod turn_status;
pub use turn_status::TurnStatus;

#[cfg(test)]
#[path = "store/tests.rs"]
mod tests;
