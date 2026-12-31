//! What the screen shows, built only from the conversation's events, so a
//! frontend that attaches later rebuilds the same state.

use super::super::tasks::{
    AgentSet, ChangeKind, DETAIL_LIMIT, EFFECT_LIMIT, OptionalAgent, UNKNOWN_ID_BYTES, bound,
    feedback_is_current, recovery_outcome, resets_card, status,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Clear, Paragraph};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

mod check_words;
mod comments;
mod conversation;
mod goals;
mod header;
mod model;
mod news;
mod presentation;
mod projection;
mod rounds;
mod session_time;
mod switch;
pub use check_words::{CheckWords, flaw};
pub(super) use goals::{first_sentence, task_goal};
pub use header::main_footer_hint;
pub use model::*;
pub use news::News;
pub(super) use presentation::{
    COMPLETION_DELIVERY_WAIT, COMPLETION_RETRY_RISK, bounded_coverage, bounded_landing,
    capitalized, change_words, is_planning_family, planning_family, planning_specialist,
    review_desk, role_belongs_to,
};
pub(in crate::lean) use presentation::{REFRAMING_HEADING, reframing_text};
pub use presentation::{
    agent_name, clean, clean_line, draw_min_term_guard, duration, fit_hint, format_clock_mm_ss,
    park_reset_label, session_action_name, session_action_words, status_label, target_name,
    truncate, wrap,
};
pub(super) use projection::session_action_message;
pub use rounds::{Moment, Round, RoundEnd, Story};
pub(in crate::lean) use switch::{AgentSwitch, profile_label};

pub const MIN_TERM_WIDTH: u16 = 12;
pub const MIN_TERM_HEIGHT: u16 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelFocus {
    Chat,
    Graph,
}

pub const ORCHESTRATOR: &str = "orchestrator";
pub const PLAN_REVIEWER: &str = "plan-reviewer";
pub const AUDITOR: &str = "auditor";
/// Lines kept in a progress card before the oldest go.
const PROGRESS_LINES: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub style: Style,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MessageEntry {
    pub id: String,
    pub sent_at: Option<i64>,
    pub sender: String,
    pub target: String,
    pub text: String,
    pub state: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompletionActionState {
    pub kind: crate::lean::daemon::SessionActionKind,
    pub result: Option<crate::lean::daemon::SessionActionResult>,
}

#[derive(Debug, Clone, Copy)]
struct SessionActionOrigin {
    completion: Option<u64>,
    requested_at: u64,
    message: u64,
    state: ActionRequestState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionRequestState {
    Pending,
    Interrupted { since: u64 },
    Handled,
}

#[derive(Debug)]
struct ActionTurnInputs {
    captured_at: u64,
    recorded: Option<HashSet<u64>>,
}

impl ActionTurnInputs {
    fn contains(&self, origin: &SessionActionOrigin, completion: Option<u64>) -> bool {
        if origin.requested_at > self.captured_at {
            return false;
        }
        if let Some(messages) = &self.recorded {
            return messages.contains(&origin.message);
        }
        match origin.state {
            ActionRequestState::Pending => true,
            ActionRequestState::Interrupted { since } => {
                // The request may still have been pending at capture time.
                since > self.captured_at || origin.requested_at > completion.unwrap_or(0)
            }
            ActionRequestState::Handled => false,
        }
    }
}

#[derive(Debug)]
struct SessionActionTurn {
    completion: Option<u64>,
    queued_at: u64,
    // Per action, retain a unique origin or the fact that attribution is ambiguous.
    requests: HashMap<crate::lean::daemon::SessionActionKind, Result<SessionActionOrigin, ()>>,
    // Membership is needed only until the turn finishes updating request states.
    inputs: Option<ActionTurnInputs>,
    comment_inputs: Vec<u64>,
}

#[derive(Debug)]
struct CommentInput {
    at: u64,
    // Whether each comment in this submitted message has been closed.
    comments: HashMap<u64, bool>,
    answered: bool,
    settled_at: Option<u64>,
}

impl CommentInput {
    fn settle(&mut self, at: u64) {
        if self.answered
            && !self.comments.is_empty()
            && self.comments.values().all(|closed| *closed)
        {
            self.settled_at.get_or_insert(at);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionResultSource {
    Local {
        delivery_uncertain: bool,
    },
    /// The request event sequence, when the result can be tied to a message.
    PersistedRequest(Option<u64>),
    PersistedFallback,
}

#[derive(Clone, Copy)]
pub(super) enum ActionMessageOrigin {
    Latest,
    Completion(u64),
    Unconfirmed,
}

#[derive(Clone, Copy)]
pub(super) struct SessionActionSettlement {
    pub completion: u64,
    pub action: crate::lean::daemon::SessionActionKind,
    pub requested_at: u64,
    pub message: u64,
}

#[derive(Debug)]
struct DeferredActionMessage {
    action: crate::lean::daemon::SessionActionKind,
    requested_at: u64,
    latest_completion: Option<u64>,
    outcome: Option<(u64, crate::lean::daemon::SessionActionResult)>,
}

/// A completion card in the projected transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionTarget {
    /// The card queued at this arrival sequence, and no other: a record of a
    /// choice knows which completion the user acted on, and its result must
    /// not follow onto work the user has moved past.
    Sequence(u64),
    /// The newest completion preceding the event being projected.
    Latest,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptCard {
    Message(MessageEntry),
    Plan {
        sent_at: Option<i64>,
        plan: String,
        tasks: usize,
        text: String,
    },
    System {
        sent_at: Option<i64>,
        title: String,
        meta: String,
        text: String,
        tone: super::theme::Tone,
    },
    Comment {
        sent_at: Option<i64>,
        id: u64,
        target: String,
        text: String,
        status: String,
    },
    Completion {
        sent_at: Option<i64>,
        /// Event sequence that queued this completion; orders it in the
        /// decision queue. `created_ms` is neither monotonic nor unique, so it
        /// cannot order items that arrived in the same millisecond. An event
        /// without a sequence reuses the last sequence the view projected.
        seq: u64,
        branch: Option<String>,
        summary: String,
        actions: Vec<CompletionActionState>,
        selected: usize,
        latest_result: Option<String>,
    },
}

impl TranscriptCard {
    pub(super) fn sent_at(&self) -> Option<i64> {
        match self {
            Self::Message(message) => message.sent_at,
            Self::Plan { sent_at, .. }
            | Self::System { sent_at, .. }
            | Self::Comment { sent_at, .. } => *sent_at,
            Self::Completion { sent_at, .. } => *sent_at,
        }
    }

    /// The event that finished the session, while the user still owes it a
    /// choice: nothing was chosen yet, or what was chosen did not work out.
    /// An action under way or done asks for nothing new.
    pub(super) fn completion_awaiting_choice(&self) -> Option<u64> {
        use crate::lean::daemon::SessionActionResult::{Queued, Succeeded};
        let Self::Completion { seq, actions, .. } = self else {
            return None;
        };
        actions
            .iter()
            .all(|action| !matches!(action.result, Some(Queued { .. } | Succeeded { .. })))
            .then_some(*seq)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaskRow {
    pub id: String,
    /// The task's database id, once it is queued.
    pub uuid: Option<String>,
    pub title: String,
    pub summary: Option<String>,
    pub reviewer_summary: Option<String>,
    /// Optional section heading in the plan document this task is assigned to.
    pub section: Option<String>,
    pub kind: String,
    pub goal: String,
    pub depends_on: Vec<String>,
    /// Peer task ids that can execute in parallel with this task.
    pub parallel_with: Vec<String>,
    pub change_kind: ChangeKind,
    pub focus: String,
    pub risks: Vec<String>,
    pub status: String,
    pub round: u64,
    /// What its worker or reviewer is doing right now.
    pub activity: String,
    /// The runtime's own checks of the worker's result, while they run.
    pub check: Option<ProjectCheck>,
    /// Why it stopped, when it stopped short of approval.
    pub reason: Option<String>,
    pub revision_token: Option<String>,
    /// The current round's bounded effect, as the daemon reported it in the
    /// task event's feedback. `None`: that round has reported no effect.
    pub effect: Option<String>,
    /// Whether the daemon or this bounded projection cut the attached effect.
    /// No text suffix is interpreted as truncation metadata.
    pub effect_cut: Option<bool>,
    /// The current round's obligation coverage
    /// (`{total, ok, issue, blocked, na, missing, unknown}`). `None`: no
    /// verdict has reported coverage; cards show `?`, never a quiet `0`.
    pub obligations: Option<Value>,
    /// How the current round's result landed
    /// (`{outcome, source, detail, ...}`). `None`: not reported yet.
    pub integration: Option<Value>,
}

impl TaskRow {
    pub(super) fn peer_node(&self) -> crate::lean::tasks::PeerNode<'_> {
        crate::lean::tasks::PeerNode {
            id: &self.id,
            depends_on: &self.depends_on,
        }
    }

    /// What the task leaves behind, in words.
    pub(super) fn delivers(&self) -> &'static str {
        if self.change_kind.has_delivery() {
            "file changes"
        } else {
            "report"
        }
    }

    /// What people call it: its title, for nobody has to know its id.
    pub fn name(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() { &self.id } else { title }
    }
}

/// The checks of a task's latest reviewed round, as they are settled. They
/// stay while the next round repairs what was found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewChecks {
    pub round: u64,
    /// The status of each check the reviewer reached; `None` while it looks.
    pub states: BTreeMap<String, Option<String>>,
    /// The most checks any round of the task had.
    pub known: usize,
}

impl ReviewChecks {
    fn record(&mut self, round: u64, check: String, status: Option<String>) {
        if round > self.round {
            self.round = round;
            self.states.clear();
        }
        if round == self.round {
            self.states.insert(check, status);
            self.known = self.known.max(self.states.len());
        }
    }

    pub fn ok(&self) -> usize {
        let settled = self.states.values().flatten();
        settled
            .filter(|state| matches!(state.as_str(), "ok" | "n/a"))
            .count()
    }

    /// The checks that did not hold.
    pub fn rejected(&self) -> impl Iterator<Item = &str> {
        self.states
            .iter()
            .filter(|(_, state)| state.as_deref().is_some_and(Self::is_rejection))
            .map(|(id, _)| id.as_str())
    }

    fn is_rejection(state: &str) -> bool {
        matches!(state, "issue" | "blocked")
    }

    /// The check the reviewer looks at right now.
    pub fn current(&self) -> Option<&str> {
        let mut open = self.states.iter().filter(|(_, state)| state.is_none());
        open.next().map(|(id, _)| id.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCheck {
    pub step: CheckStep,
    /// When this step began, if known.
    pub since_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStep {
    /// The checks of another task run first.
    Waiting,
    Running {
        command: String,
        position: u64,
        total: u64,
        /// The command failed and now runs on the code before the task.
        at_base: bool,
        /// Where its output appears while it runs.
        log: std::path::PathBuf,
    },
}

/// The daemon's open offer to have the whole project reviewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewOffer {
    /// Sequence of the `review_offered` event.
    pub seq: u64,
    pub files: u64,
    pub lines: u64,
}

/// An approval dialog of an agent CLI that waits for a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApproval {
    pub request: String,
    /// Event sequence that queued this dialog; orders it in the decision queue.
    /// A re-published dialog keeps the sequence of the request the user first
    /// saw, so it keeps its position; an escalation re-stamps it to the
    /// `approval_escalated` sequence, the moment the user becomes responsible.
    /// An event without a sequence reuses the last sequence the view projected.
    pub seq: u64,
    pub role: String,
    pub provider: String,
    pub summary: String,
    /// The orchestrator decides it first; the user may still answer.
    pub orchestrator: bool,
    /// `(id, label, decision)` of each choice.
    pub options: Vec<(String, String, String)>,
}

impl PendingApproval {
    /// Whether the user owes this dialog an answer. The queue, the count of
    /// dialogs left with the orchestrator, a stage card's decision count and
    /// that card's inspector example all ask this one question, and they read
    /// the same field: an inverted test written at each site is what let the
    /// inspector example show an orchestrator-held dialog the count beside it
    /// excluded. Escalation is what moves a dialog here, so the rule is named
    /// after that moment rather than after the field that stores it.
    pub(in crate::lean::tui) fn awaits_user(&self) -> bool {
        !self.orchestrator
    }
}

/// Extra contract metadata per task id used by changes of the plan and the graph.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskMeta {
    /// Approved historical result displayed while the replacement plan awaits consent.
    pub retained: bool,
    pub deferred: bool,
    pub outputs: Vec<String>,
    pub acceptance_criteria: Vec<crate::lean::tasks::AcceptanceCriterion>,
    pub result_inputs: Vec<crate::lean::tasks::ResultInput>,
    pub quality_gate: bool,
    pub own_agent: Option<String>,
    pub options_for: Option<String>,
    pub open_decisions: Option<Vec<String>>,
    pub planning_inputs: Vec<String>,
}

/// One runtime agent: the orchestrator, the plan reviewer, the auditor,
/// and each task's worker and reviewer (shown together on one task card). Keys are `orchestrator`,
/// `plan-reviewer`, `auditor`, `worker:t1`, `reviewer:t1`.
#[derive(Debug, Default)]
pub struct View {
    /// What the orchestrator suggested for the goal, until the user chose.
    pub suggested_agents: Vec<crate::lean::tasks::SuggestedAgent>,
    pub chosen_agents: Option<AgentSet>,
    pub plan_head_revision: i64,
    pub task_meta: HashMap<String, TaskMeta>,
    pub workflow_phase: Option<String>,
    /// When the currently displayed session phase began.
    pub(super) workflow_sent_at: Option<i64>,
    pub session_branch: Option<String>,
    pub(super) session_time: session_time::SessionTime,
    pub interview_question: Option<(u64, crate::lean::interview::Question)>,
    /// Full proposed scope attached to the pending transition decision.
    pub scope_confirmation_summary: Option<String>,
    pub user_decision: bool,
    pub requirements_summary: String,
    pub requirements_progress: Option<(bool, String)>,
    latest_user_message: u64,
    latest_chat_input: u64,
    comment_inputs: HashMap<u64, CommentInput>,
    /// Most recent completion or user message that can supersede an earlier card.
    pub(super) completion_history_after: u64,
    /// Sequence of the newest completion projected from history.
    latest_completion: Option<u64>,
    /// Unsettled persisted requests, including those available only by message ID.
    session_action_origins:
        HashMap<crate::lean::daemon::SessionActionKind, Vec<SessionActionOrigin>>,
    /// Requests with more than one possible origin in the submission history.
    deferred_action_messages: HashMap<u64, DeferredActionMessage>,
    /// Completions confirmed after an ambiguous message entered history.
    resolved_action_messages: HashMap<u64, u64>,
    /// User messages for a historical card or whose origin is still unknown.
    nonblocking_action_messages: std::collections::HashSet<String>,
    /// Completion context and possible action inputs at the start of each turn.
    session_action_turns: HashMap<String, SessionActionTurn>,
    /// Started turns that may have admitted a PR call with an untagged result.
    untagged_pr_turns: std::collections::HashSet<String>,
    /// Daemon interruption awaiting the start of a fresh turn.
    pr_turn_interruption: Option<u64>,
    /// Transcript position of the latest result shown at session level.
    session_action_outcome: Option<usize>,
    /// Sequence of the latest persisted action result on each completion.
    session_action_result_seqs: HashMap<u64, u64>,
    persisted_action_seqs:
        HashMap<(u64, crate::lean::daemon::SessionActionKind), (u64, ActionResultSource)>,
    pub comment_scopes: HashMap<u64, (Option<u64>, Option<String>)>,
    /// Local projection revision; repeated frames do not rebuild graph layout.
    pub layout_revision: u64,
    /// How many check events arrived: an open Checks tab refetches on change.
    pub check_events: u64,
    /// Latest check event for each plan-local task id; unrelated tasks do not
    /// invalidate an open inspector. Entries are bounded by task count.
    pub task_check_events: HashMap<String, u64>,
    /// What the reviewer said about each check, by plan-local task id.
    pub review_checks: HashMap<String, ReviewChecks>,
    /// What became of each task round by round, by plan-local task id.
    pub stories: HashMap<String, Story>,
    /// The last thing worth a scene that happened to each task, and when.
    moments: HashMap<String, (Moment, i64)>,
    /// The last outcome of each task and the event that brought it.
    outcomes: HashMap<String, (u64, news::Outcome)>,
    /// The words the worker handed its latest result in with, by plan-local
    /// task id. [`View::handed_in`] tells whether they still hold.
    handovers: HashMap<String, String>,
    /// What the session is about, in the first words of its scope.
    pub goal: String,
    /// How much each writer changed so far, by the database id of its task.
    pub changes: HashMap<String, crate::lean::git::ChangeStat>,
    pub transcript: Vec<Entry>,
    pub tasks: Vec<TaskRow>,
    /// The plan the task rows show.
    pub plan: Option<String>,
    /// Full Markdown document of the latest proposed plan.
    pub plan_doc: String,
    /// Latest submitted plan before it is published.
    pub plan_preview: Option<String>,
    /// The orchestrator's current activity, while it works.
    pub activity: Option<String>,
    pub idle: bool,
    /// A code review was started here, which needs no message and no goal.
    pub code_reviewed: bool,
    pub after: u64,
    /// Source timestamp for cards produced by the event currently being projected.
    event_created_ms: Option<i64>,
    pub agents: HashMap<String, Agent>,
    pub newest_planning_attempts: HashMap<String, PlanningAttempt>,
    planning_families: HashMap<String, PlanningFamilyState>,
    /// Messages between agents by (sender key, recipient key).
    pub links: HashMap<(String, String), Link>,
    /// Every message to or from an agent, by its key, for its details.
    pub mailbox: HashMap<String, Vec<String>>,
    /// The user's comments by id, deleted ones included.
    pub comments: BTreeMap<u64, Comment>,
    pub comment_progress: BTreeMap<u64, CommentProgress>,
    /// The latest review of the plan reviewer and the auditor, as lines.
    pub reviews: HashMap<String, Vec<String>>,
    /// Raw failure of the current plan’s final audit, cleared when it restarts.
    pub audit_error: Option<String>,
    /// What the last audit came to, with what the runtime added to it: it also
    /// rejects a result with tasks that were not approved.
    pub audit_outcome: Option<Value>,
    /// The last turn of the orchestrator or the planner failed.
    pub planning_stopped: bool,
    /// The user paused new plan work.
    pub paused: bool,
    /// Who decides what agents may do.
    pub approval_mode: super::approval::ApprovalMode,
    /// Approval dialogs of agent CLIs that wait for a decision.
    pub approvals: Vec<PendingApproval>,
    /// Until it is answered.
    pub review_offer: Option<ReviewOffer>,

    /// Structured messages with observed actual states.
    pub messages: Vec<MessageEntry>,
    /// Structured cards for rendering the conversation.
    pub cards: Vec<TranscriptCard>,
    /// A reviewed scope proposal awaits acceptance while the live graph keeps its progress.
    pub pending_scope_revision: bool,
    pub plan_revision_token: Option<String>,
    pub conversation_revision_token: Option<String>,
    /// Agent key of each running turn.
    roles: HashMap<String, String>,
    pub(super) execution_queue: HashMap<String, usize>,
    /// What each running agent is busy with, as its CLI's screen shows it.
    pub(super) doing: HashMap<String, crate::lean::native::Doing>,
    /// Since when nothing new has come from an agent, once that takes longer.
    pub(super) quiet_since: HashMap<String, i64>,
    comment_turns: HashMap<String, Vec<u64>>,
    successor_profiles: HashMap<String, String>,
    /// Recipient of each shown message to an agent, by mail id.
    mail: HashMap<u64, String>,
    /// Task row index by the task's database id.
    task_rows: HashMap<String, usize>,
    /// Full reason of each stop in the attention queue, by the task's
    /// database id or the session role.
    pub(super) stop_reasons: HashMap<String, String>,
}

pub fn dim() -> Style {
    super::theme::Theme::from_env().dim()
}

impl View {
    fn has_other_user_input_since_completion(&self, request_at: u64) -> bool {
        let completion = self.latest_completion.unwrap_or(0);
        self.latest_chat_input > completion
            || self.comment_inputs.values().any(|input| {
                input.at > completion && input.settled_at.is_none_or(|at| at >= request_at)
            })
    }

    pub(super) fn session_action_outcome(&self) -> Option<(&str, &str, super::theme::Tone)> {
        let TranscriptCard::System {
            title, text, tone, ..
        } = self.cards.get(self.session_action_outcome?)?
        else {
            return None;
        };
        Some((title, text, *tone))
    }

    fn show_session_action_result(
        &mut self,
        action: crate::lean::daemon::SessionActionKind,
        result: &crate::lean::daemon::SessionActionResult,
    ) {
        use super::theme::Tone;
        use crate::lean::daemon::SessionActionResult::{Failed, MissingInputs, Queued, Succeeded};

        let tone = match result {
            Succeeded { .. } => Tone::Done,
            Queued { .. } => Tone::Queued,
            Failed { .. } | MissingInputs { .. } => Tone::Failed,
        };
        self.session_action_outcome = Some(self.cards.len());
        self.system_card(
            session_action_name(action),
            session_action_words(result),
            tone,
        );
    }

    /// Update the action outcome on the completion identified by `target`,
    /// including cards that have left the decision queue.
    pub fn set_session_action_result(
        &mut self,
        target: CompletionTarget,
        action: crate::lean::daemon::SessionActionKind,
        result: crate::lean::daemon::SessionActionResult,
    ) -> bool {
        self.update_session_action_result(
            target,
            action,
            result,
            self.after,
            ActionResultSource::PersistedRequest(None),
        )
        .is_ok()
    }

    pub(super) fn set_local_session_action_result(
        &mut self,
        completion: u64,
        action: crate::lean::daemon::SessionActionKind,
        result: crate::lean::daemon::SessionActionResult,
        submitted_after: u64,
        delivery_uncertain: bool,
    ) {
        let _ = self.update_session_action_result(
            CompletionTarget::Sequence(completion),
            action,
            result,
            submitted_after,
            ActionResultSource::Local { delivery_uncertain },
        );
    }

    fn record_session_action_result(
        &mut self,
        completion: u64,
        action: crate::lean::daemon::SessionActionKind,
        result: crate::lean::daemon::SessionActionResult,
        at: u64,
        source: ActionResultSource,
    ) -> Result<(), crate::lean::daemon::SessionActionResult> {
        self.update_session_action_result(
            CompletionTarget::Sequence(completion),
            action,
            result,
            at,
            source,
        )
    }

    fn update_session_action_result(
        &mut self,
        target: CompletionTarget,
        action: crate::lean::daemon::SessionActionKind,
        result: crate::lean::daemon::SessionActionResult,
        at: u64,
        source: ActionResultSource,
    ) -> Result<(), crate::lean::daemon::SessionActionResult> {
        let Some(index) = self.completion_target_index(&target) else {
            return Err(result);
        };
        let Some(TranscriptCard::Completion {
            seq,
            actions,
            selected,
            latest_result,
            ..
        }) = self.cards.get_mut(index)
        else {
            return Err(result);
        };
        let Some(index) = actions.iter().position(|entry| entry.kind == action) else {
            return Err(result);
        };
        let entry = &mut actions[index];
        let persisted = !matches!(source, ActionResultSource::Local { .. });
        let prior = self.persisted_action_seqs.get(&(*seq, action)).copied();
        if let ActionResultSource::PersistedRequest(Some(requested_at)) = source
            && let Some((_, ActionResultSource::PersistedRequest(Some(displayed_at)))) = prior
            && displayed_at > requested_at
        {
            return Err(result);
        }
        if prior.is_some_and(|(seq, prior)| {
            seq > at && (persisted || matches!(prior, ActionResultSource::PersistedRequest(_)))
        }) || (!persisted && entry.result.as_ref() == Some(&result))
        {
            return Ok(());
        }
        if persisted {
            self.persisted_action_seqs
                .insert((*seq, action), (at, source));
        }
        // A chat turn can identify the card without owning its local request.
        // Keep its outcome readable if a separate submission needs this row.
        let displaced = match prior {
            Some((prior_seq, ActionResultSource::PersistedFallback))
                if !persisted && prior_seq > at =>
            {
                self.persisted_action_seqs.remove(&(*seq, action));
                if self.session_action_result_seqs.get(seq) == Some(&prior_seq) {
                    self.session_action_result_seqs.remove(seq);
                }
                entry.result.take()
            }
            _ => None,
        };
        // A result for another action can update its own row without
        // replacing the card summary from later persisted history.
        if self
            .session_action_result_seqs
            .get(seq)
            .is_none_or(|seq| *seq <= at)
        {
            if persisted {
                self.session_action_result_seqs.insert(*seq, at);
            }
            *selected = index;
            use crate::lean::daemon::SessionActionResult::{
                Failed, MissingInputs, Queued, Succeeded,
            };
            *latest_result = Some(match &result {
                Queued { .. } => "Action queued for the existing session orchestrator.".into(),
                Succeeded { summary } => summary.clone(),
                Failed { .. }
                    if matches!(
                        source,
                        ActionResultSource::Local {
                            delivery_uncertain: true
                        }
                    ) =>
                {
                    format!(
                        "{} · delivery uncertain. {COMPLETION_DELIVERY_WAIT} {COMPLETION_RETRY_RISK}",
                        session_action_name(action)
                    )
                }
                Failed { details } => format!("Failed: {details}"),
                MissingInputs { inputs } => format!("Missing inputs: {}", inputs.join(", ")),
            });
        }
        entry.result = Some(result);
        if let Some(displaced) = displaced {
            self.show_session_action_result(action, &displaced);
        }
        Ok(())
    }

    pub fn apply(&mut self, event: &Value) {
        self.project_event(event, ActionMessageOrigin::Latest);
    }

    pub(super) fn project_event(
        &mut self,
        event: &Value,
        action_origin: ActionMessageOrigin,
    ) -> Option<SessionActionSettlement> {
        self.session_time.observe(event);
        projection::apply(self, event, action_origin)
    }

    /// The optional agents of the goal, as the daemon would answer now.
    pub fn goal_agents(&self) -> AgentSet {
        let suggested = || crate::lean::store::suggested_set(&self.suggested_agents);
        self.chosen_agents.clone().unwrap_or_else(suggested)
    }

    /// How many of the optional agents work on the goal.
    pub fn agents_label(&self) -> String {
        let chosen = self.goal_agents();
        let own = |agent: &&OptionalAgent| matches!(agent, OptionalAgent::Own(_));
        let own = chosen.iter().filter(own).count();
        let all = AgentSet::all().iter().count() + own;
        format!("agents {}/{all}", chosen.iter().count())
    }

    /// How much the writer of `task` changed so far; nothing is not worth a
    /// word.
    pub fn change_stat(&self, task: &TaskRow) -> Option<crate::lean::git::ChangeStat> {
        let stat = self.changes.get(task.uuid.as_deref()?)?;
        (stat.files > 0).then_some(*stat)
    }

    /// What the latest result of `task` was handed in with. The daemon cuts
    /// it for its cards; the worker's own words go on where they are known
    /// and still those of this result.
    pub fn handed_in<'a>(&'a self, task: &'a TaskRow) -> Option<&'a str> {
        let effect = task.effect.as_deref()?;
        let kept = effect.trim_end_matches(crate::lean::tasks::CUT_MARK);
        let whole = self.handovers.get(&task.id);
        let whole = whole.filter(|whole| whole.starts_with(kept));
        Some(whole.map_or(effect, String::as_str))
    }

    /// The session has the scope `scope` from now on; an empty one says
    /// nothing about it.
    fn learn_goal(&mut self, scope: &str) {
        let goal = goals::scope_goal(scope);
        if !goal.is_empty() {
            self.goal = goal;
        }
    }

    /// What just happened to `task`, and how many milliseconds ago.
    pub fn moment(&self, task: &str) -> Option<(Moment, i64)> {
        let (moment, at) = self.moments.get(task)?;
        let ago = crate::lean::store::now_ms() - at;
        (0..Moment::LASTS_MS)
            .contains(&ago)
            .then_some((*moment, ago))
    }

    /// The time until the next of these moments is over.
    pub(super) fn moment_ends_in(&self) -> Option<std::time::Duration> {
        let left = self.moments.keys().filter_map(|task| {
            let (_, ago) = self.moment(task)?;
            u64::try_from(Moment::LASTS_MS - ago).ok()
        });
        left.min().map(std::time::Duration::from_millis)
    }

    pub fn task_downstream_dependents(&self, task_id: &str) -> Vec<String> {
        super::plan_order::downstream_unfinished_dependents(self, task_id)
    }

    /// The agents of the session without those whose task has left the plan.
    pub(super) fn current_agents(&self) -> impl Iterator<Item = &String> {
        self.agents.keys().filter(|key| {
            crate::lean::task_role(key)
                .is_none_or(|(id, _)| self.tasks.iter().any(|task| task.id == id))
        })
    }

    pub fn task_bottleneck_count(&self, task_id: &str) -> usize {
        self.task_downstream_dependents(task_id).len()
    }

    /// For how many minutes nothing new has come from the agent `key`, once it
    /// is so long that it may be stuck. A model thinks for minutes as a rule.
    pub(super) fn quiet_minutes(&self, key: &str) -> Option<u64> {
        const UNUSUAL: i64 = 10;
        let runs = !self.paused && self.agents.get(key)?.running;
        let since = self.quiet_since.get(key)?;
        let minutes = (crate::lean::store::now_ms() - since) / 60_000;
        (runs && minutes >= UNUSUAL).then_some(minutes as u64)
    }

    /// The one task that holds back the most others, and how many. Where
    /// several hold back as many, none of them stands out.
    pub fn most_awaited(&self) -> Option<(&str, usize)> {
        let mut most: Option<(&str, usize)> = None;
        let mut alone = false;
        for task in &self.tasks {
            // Whoever waits holds nobody back: the one before does.
            if !super::taskinfo::waiting_on(self, task).is_empty() {
                continue;
            }
            let waiting = self.task_bottleneck_count(&task.id);
            match most {
                Some((_, known)) if waiting < known => {}
                Some((_, known)) if waiting == known => alone = false,
                _ => (most, alone) = (Some((task.id.as_str(), waiting)), true),
            }
        }
        most.filter(|(_, waiting)| alone && *waiting > 1)
    }

    pub fn critical_path_chain(&self) -> Vec<String> {
        super::plan_order::critical_path_tasks(self)
    }

    pub(in crate::lean::tui) fn queued_position(&self, key: &str) -> Option<usize> {
        if !is_planning_family(key) {
            return self.execution_queue.get(key).copied();
        }
        let working = self.planning_families.get(key).is_some_and(|state| {
            state
                .live
                .iter()
                .any(|attempt| attempt.started && !self.execution_queue.contains_key(&attempt.role))
        });
        if working {
            return None;
        }
        self.execution_queue
            .iter()
            .filter(|(role, _)| role_belongs_to(role, key))
            .map(|(_, position)| *position)
            .min()
    }

    pub(in crate::lean::tui) fn newest_started_planning_role(&self, family: &str) -> Option<&str> {
        self.planning_families
            .get(family)?
            .live
            .iter()
            .rev()
            .find(|attempt| attempt.started)
            .map(|attempt| attempt.role.as_str())
    }

    pub(in crate::lean::tui) fn live_planning_attempts(&self, family: &str) -> usize {
        self.planning_families
            .get(family)
            .map_or(0, |state| state.live.len())
    }

    pub(in crate::lean::tui) fn latest_family_round(&self, key: &str) -> u64 {
        if !is_planning_family(key) {
            return 0;
        }
        let turns = self
            .agents
            .get(key)
            .map_or(0, |agent| u64::from(agent.turns));
        turns
            .saturating_add(self.live_planning_attempts(key) as u64)
            .saturating_sub(1)
    }

    pub(super) fn task_by_id(&self, id: &str) -> Option<&TaskRow> {
        self.tasks.iter().find(|task| task.id == id)
    }

    pub(super) fn task_by_id_or_uuid(&self, id: &str) -> Option<&TaskRow> {
        self.tasks
            .iter()
            .find(|task| task.id == id || task.uuid.as_deref() == Some(id))
    }

    pub(super) fn task_for_role(&self, key: &str) -> Option<&TaskRow> {
        let (id, _) = crate::lean::task_role(key)?;
        self.task_by_id(id)
    }

    pub(super) fn task_row_round(&self, key: &str) -> Option<u64> {
        self.task_for_role(key).map(|task| task.round)
    }

    pub(in crate::lean::tui) fn latest_agent_round(&self, key: &str) -> u64 {
        if is_planning_family(key) {
            return self.latest_family_round(key);
        }
        self.agents.get(key).map_or(0, Agent::latest_round)
    }

    pub fn agent_live_clock(&self, key: &str, ascii: bool) -> Option<String> {
        let prefix = if ascii { "T+" } else { "⏱ " };
        let elapsed = |agent: &Agent| {
            let started_ms = agent.started_ms?;
            let elapsed_ms = crate::lean::store::now_ms()
                .saturating_sub(started_ms)
                .max(0) as u64;
            Some(format!(
                "{prefix}{}",
                format_clock_mm_ss(elapsed_ms.saturating_add(agent.busy_ms))
            ))
        };
        if let Some(agent) = self.agents.get(key).filter(|agent| agent.running)
            && let Some(clock) = elapsed(agent)
        {
            return Some(clock);
        }
        let task_id = key.split_once(':').map_or(key, |(_, id)| id);
        [format!("worker:{task_id}"), format!("reviewer:{task_id}")]
            .iter()
            .find_map(|role| {
                self.agents
                    .get(role)
                    .filter(|agent| agent.running)
                    .and_then(elapsed)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::local_time::local_datetime;
    use crate::lean::tui::theme::Tone;
    use crate::lean::{PLANNER, Store};
    use serde_json::json;

    #[test]
    fn a_goal_has_its_suggested_agents_until_the_user_chooses() {
        use crate::lean::tasks::OptionalAgent::{FinalAudit, Testing};
        let mut view = View::default();
        assert_eq!(view.goal_agents(), AgentSet::default());
        assert_eq!(view.agents_label(), "agents 7/8");
        let suggested = json!([{"agent": "testing", "reason": "Touches retries"}]);
        view.apply(&event(
            1,
            None,
            "scope_confirmation_requested",
            json!({"agents": suggested}),
        ));
        assert_eq!(view.goal_agents(), AgentSet::NONE.with(Testing));
        assert_eq!(view.suggested_agents[0].reason, "Touches retries");
        let chosen = json!({"agents": ["final_audit"]});
        view.apply(&event(1, None, "agents_chosen", chosen.clone()));
        assert_eq!(view.goal_agents(), AgentSet::NONE.with(FinalAudit));

        view.apply(&event(1, None, "workflow", json!({"phase": "planning"})));
        assert_eq!(view.goal_agents(), AgentSet::NONE.with(FinalAudit));
        let next_goal = json!({"phase": "interview", "interview_entry": true});
        for start in [
            ("workflow", next_goal),
            ("code_review_fix_started", json!({})),
        ] {
            view.apply(&event(1, None, "agents_chosen", chosen.clone()));
            view.apply(&event(1, None, start.0, start.1));
            assert_eq!(view.goal_agents(), AgentSet::default());
        }
    }

    #[test]
    fn turn_branch_is_replayed_and_cleared_when_unreported() {
        let mut view = View::default();
        view.apply(&event(
            0,
            Some("t"),
            "turn_queued",
            json!({"role":"orchestrator","provider":"pi"}),
        ));
        assert!(!view.agents[ORCHESTRATOR].running);
        assert_eq!(view.agents[ORCHESTRATOR].activity, "waiting for execution");
        view.apply(&event(
            1,
            Some("t"),
            "turn_started",
            json!({"role":"orchestrator", "branch":"feature/tasks"}),
        ));
        assert_eq!(
            view.agents[ORCHESTRATOR].branch.as_deref(),
            Some("feature/tasks")
        );
        view.apply(&event(
            2,
            Some("next"),
            "turn_started",
            json!({"role":"orchestrator"}),
        ));
        assert_eq!(view.agents[ORCHESTRATOR].branch, None);
    }

    #[test]
    fn interview_reframing_is_one_card_between_the_request_and_the_question() {
        let request = event(
            1,
            None,
            "message",
            json!({"author":"user","text":"original request","seq":1}),
        );
        let reframing = event(
            2,
            Some("t"),
            "interview_reframing",
            json!({
                "expert_contrast":"contrast","rawest_material":"material",
                "methods_and_tools":"methods","independent_evidence":"evidence",
                "reframed_request":"rewrite","source_text":"original request"
            }),
        );
        let question = event(
            3,
            Some("t"),
            "message",
            json!({"author":"orchestrator","text":"normal question"}),
        );
        let mut view = View::default();
        for event in [&request, &reframing, &question] {
            view.apply(event);
        }
        let cards: Vec<_> = view
            .cards
            .iter()
            .map(|card| match card {
                TranscriptCard::Message(message) => (message.sender.clone(), message.text.clone()),
                TranscriptCard::System { title, text, .. } => (title.clone(), text.clone()),
                other => panic!("unexpected card {other:?}"),
            })
            .collect();
        assert_eq!(cards.len(), 3, "{cards:?}");
        assert_eq!(cards[0].1, "original request");
        assert_eq!(
            cards[1],
            (
                "Interview reframing".to_owned(),
                "Expert contrast\ncontrast\n\nPrimary material\nmaterial\n\nMethods and tools\nmethods\n\nIndependent evidence\nevidence\n\nReframed request\nrewrite".to_owned()
            )
        );
        assert_eq!(cards[2].1, "normal question");
        assert!(!view.user_decision);
        assert!(view.interview_question.is_none() && view.scope_confirmation_summary.is_none());

        let mut older = View::default();
        older.apply(&request);
        older.apply(&question);
        assert_eq!(older.cards.len(), 2);
    }

    #[test]
    fn newest_planning_attempt_survives_late_events_of_older_attempts() {
        let family = "planning-analysis";
        let role = |attempt: &str| json!({"role":format!("{family}:{attempt}"),"status":"failed"});
        let newest = |view: &View| view.newest_planning_attempts[family].clone();
        let attempt = |name: &str| PlanningAttempt {
            role: format!("{family}:{name}"),
            turn: format!("turn-{name}"),
        };
        let mut view = View::default();
        for (seq, turn, kind) in [
            (1, "a", "turn_queued"),
            (2, "b", "turn_queued"),
            (3, "a", "turn_started"),
            (4, "a", "turn_finished"),
            (5, "b", "turn_started"),
            (6, "b", "turn_finished"),
        ] {
            let id = format!("turn-{turn}");
            view.apply(&event(seq, Some(&id), kind, role(turn)));
            let expected = if seq == 1 { "a" } else { "b" };
            assert_eq!(newest(&view), attempt(expected), "{kind} {turn}");
        }
        // A start without its queue event is a new attempt.
        view.apply(&event(7, Some("turn-c"), "turn_started", role("c")));
        assert_eq!(newest(&view), attempt("c"));

        let mut finished = View::default();
        finished.apply(&event(1, Some("turn-a"), "turn_finished", role("a")));
        assert_eq!(newest(&finished), attempt("a"));
        finished.apply(&event(
            2,
            Some("w"),
            "turn_queued",
            json!({"role":"worker:x"}),
        ));
        assert_eq!(finished.newest_planning_attempts.len(), 1);
    }

    #[test]
    fn scope_confirmation_projection_keeps_full_summary_separate_from_question() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "user_decision_requested",
            serde_json::json!({"id":"scope","context":"Confirm scope.","question":"Proceed?","options":["Confirm","Change"]}),
        ));
        let summary = "Entire scope with an unbounded-length summary".repeat(1000);
        view.apply(&event(
            2,
            None,
            "scope_confirmation_requested",
            serde_json::json!({"summary":summary}),
        ));
        assert_eq!(
            view.scope_confirmation_summary.as_deref(),
            Some(summary.as_str())
        );
        assert_eq!(
            view.interview_question.as_ref().unwrap().1.context,
            "Confirm scope."
        );
    }

    fn event(seq: u64, turn: Option<&str>, kind: &str, payload: Value) -> Value {
        json!({"seq": seq, "turn_id": turn, "kind": kind, "payload": payload})
    }

    const REASON: &str = "usage limit reached 👩‍💻 e\u{301}\u{1b}[31m, try later";
    const SWITCHED_AT: i64 = 1_700_000_005_000;
    const RESETS_AT: i64 = 1_700_003_600_000;

    fn switched_turn(role: &str, started: Value) -> [Value; 4] {
        let at = |ms: i64, turn: &str, kind: &str, payload: Value| json!({"turn_id": turn, "kind": kind, "created_ms": ms, "payload": payload});
        let (from, to) = (format!("{role}/1"), format!("{role}/2"));
        let mut started = started;
        started["role"] = role.into();
        started["provider"] = "claude".into();
        started["profile"] = "opus".into();
        [
            at(
                SWITCHED_AT - 4_000,
                &from,
                "turn_queued",
                json!({"role": role, "provider": "claude"}),
            ),
            at(SWITCHED_AT - 3_000, &from, "turn_started", started),
            at(
                SWITCHED_AT,
                &from,
                "turn_finished",
                json!({"role": role, "status": "failed", "error": REASON, "prompt_bytes": 40, "switched_to": to}),
            ),
            at(
                SWITCHED_AT,
                &from,
                "agent_switched",
                json!({
                    "role": role, "from_profile": "opus", "from_provider": "claude",
                    "to_profile": "sonnet", "to_provider": "codex", "cause": "quota",
                    "reason": REASON, "resets_at_ms": RESETS_AT, "from_turn": from,
                    "to_turn": to, "launched": true
                }),
            ),
        ]
    }

    fn assert_names_the_switch(text: &str) {
        for expected in [
            "opus (claude) → sonnet (codex)",
            "usage limit reached",
            "usage limit reached 👩‍💻 e\u{301}, try later",
            &local_datetime(RESETS_AT).unwrap(),
        ] {
            assert!(
                text.contains(expected),
                "{expected:?} missing from {text:?}"
            );
        }
        assert!(!text.contains('\u{1b}'), "{text:?}");
    }

    #[test]
    fn a_switched_turn_is_a_step_and_not_a_failure_for_every_role() {
        let tasks = [
            event(
                1,
                None,
                "plan_proposed",
                json!({"plan":"p","tasks":[{"id":"t1","title":"Task","change_kind":"code"}]}),
            ),
            event(
                2,
                None,
                "task",
                json!({"id":"t1","task":"uuid","status":"working","round":1}),
            ),
        ];
        let at = local_datetime(SWITCHED_AT).unwrap();
        for (role, key) in [
            ("worker:uuid", "worker:t1"),
            ("reviewer:uuid", "reviewer:t1"),
            (ORCHESTRATOR, ORCHESTRATOR),
            (PLANNER, PLANNER),
            (AUDITOR, AUDITOR),
        ] {
            let events: Vec<_> = tasks
                .iter()
                .cloned()
                .chain(switched_turn(role, json!({"comments": [7]})))
                .enumerate()
                .map(|(index, mut event)| {
                    event["seq"] = (index + 1).into();
                    event
                })
                .collect();
            let mut live = View::default();
            for event in &events {
                live.apply(event);
            }

            let cards: Vec<_> = live
                .cards
                .iter()
                .filter_map(|card| match card {
                    TranscriptCard::System {
                        title,
                        text,
                        tone,
                        sent_at,
                        ..
                    } => {
                        assert_ne!(*tone, Tone::Failed, "{role}: {text}");
                        (title == "Agent switched").then_some((text, *sent_at))
                    }
                    _ => None,
                })
                .collect();
            let [(card, sent_at)] = cards[..] else {
                panic!("{role}: one switch card expected, got {cards:?}");
            };
            assert_eq!(sent_at, Some(SWITCHED_AT), "{role}");
            assert!(card.starts_with(&agent_name(key)), "{card}");
            assert_names_the_switch(card);

            let activity = match role {
                ORCHESTRATOR => live.activity.as_deref().unwrap(),
                "worker:uuid" | "reviewer:uuid" => &live.tasks[0].activity,
                _ => &live.agents[key].activity,
            };
            assert_names_the_switch(activity);
            assert!(activity.contains(&at), "{activity}");

            assert_eq!(live.audit_error, None, "{role}");
            assert!(
                live.comment_progress
                    .values()
                    .all(|progress| progress.state != "failed" && progress.error.is_none()),
                "{role}: {:?}",
                live.comment_progress
            );
            assert!(
                live.transcript
                    .iter()
                    .all(|entry| !entry.text.contains('✗')),
                "{role}"
            );

            let agent = &live.agents[key];
            assert!(!agent.running, "{role}");
            assert_eq!(agent.turns, 1, "{role}");
            assert_eq!(agent.last_ms, Some(3_000), "{role}");
            assert_eq!(agent.profiled_provider(), "sonnet (codex)", "{role}");

            let mut replayed = View::default();
            for event in &events {
                replayed.apply(event);
            }
            assert_eq!(replayed.cards, live.cards);
            assert_eq!(replayed.tasks, live.tasks);
            assert_eq!(replayed.agents, live.agents);
            assert_eq!(replayed.activity, live.activity);

            let successor = format!("{role}/2");
            live.apply(&event(
                90,
                Some(&successor),
                "turn_started",
                json!({"role": role, "provider": "codex", "profile": "opus", "comments": [7]}),
            ));
            assert_eq!(
                live.agents[key].profiled_provider(),
                "sonnet (codex)",
                "{role}"
            );
            live.apply(&event(
                91,
                Some(&successor),
                "turn_finished",
                json!({"role": role, "status": "done"}),
            ));
            assert!(
                live.comment_progress
                    .values()
                    .all(|progress| progress.state != "failed"),
                "{role}"
            );
        }
    }

    #[test]
    fn a_switched_turn_clears_an_unadmitted_pr_turn_and_settles_nothing() {
        use crate::lean::daemon::SessionActionKind::ContinueWork;
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "session_completed",
            json!({"summary": "Finished"}),
        ));
        view.apply(&event(
            2,
            None,
            "message",
            json!({"author": "user", "seq": 7, "text": ContinueWork.request_text()}),
        ));
        let captured = json!({"role": "orchestrator", "action_messages": [7], "comments": []});
        view.apply(&event(3, Some("blocked"), "turn_started", captured.clone()));
        view.apply(&event(
            4,
            Some("blocked"),
            "turn_finished",
            json!({"role": "orchestrator", "status": "failed", "prompt_bytes": null, "switched_to": "successor"}),
        ));
        assert!(view.untagged_pr_turns.is_empty());
        assert!(
            view.session_action_origins[&ContinueWork]
                .iter()
                .all(|origin| origin.state == ActionRequestState::Pending)
        );
        view.apply(&event(5, Some("successor"), "turn_started", captured));
        let settled = view
            .project_event(
                &event(
                    6,
                    Some("successor"),
                    "session_action_result",
                    json!({"action": ContinueWork, "result": {"status": "succeeded", "summary": "Continued"}}),
                ),
                ActionMessageOrigin::Latest,
            )
            .expect("the successor settles the pending request");
        assert_eq!((settled.message, settled.completion), (7, 1));
    }

    #[test]
    fn comments_of_a_switched_turn_settle_with_a_successor_that_never_announced() {
        let mut view = View::default();
        let events = switched_turn(ORCHESTRATOR, json!({"comments": [7]}));
        for event in &events {
            view.apply(event);
        }
        assert_eq!(view.comment_progress[&7].state, "addressing");
        view.apply(&event(
            9,
            Some("orchestrator/2"),
            "turn_finished",
            json!({"role": "orchestrator", "status": "failed", "error": "no CLI"}),
        ));
        assert_eq!(view.comment_progress[&7].state, "failed");
        assert_eq!(view.comment_progress[&7].error.as_deref(), Some("no CLI"));
    }

    #[test]
    fn events_written_by_the_store_project_the_switch() {
        use crate::lean::native::blocks::{BlockCause, ProviderBlock};
        use crate::lean::store::provider_blocks::SwitchRequest;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap().id;
        let blocked = store
            .start_turn(&conversation, PLANNER, "claude", 0, None)
            .unwrap();
        let block = ProviderBlock {
            cause: BlockCause::CliMissing,
            reason: "claude: command not found".into(),
            resets_at_ms: None,
        };
        store
            .switch_turn(SwitchRequest {
                blocked_turn: &blocked.id,
                role: PLANNER,
                from_profile: "opus",
                from_provider: "claude",
                to_profile: "sonnet",
                to_provider: "codex",
                block: &block,
                learned: None,
                launched: false,
                prompt_bytes: None,
                upto_message: 0,
                plan_id: None,
            })
            .unwrap();
        let mut view = View::default();
        for stored in store.events_since(&conversation, 0, 100).unwrap() {
            view.apply(&serde_json::to_value(stored).unwrap());
        }
        let [TranscriptCard::System { title, text, .. }] = &view.cards[..] else {
            panic!("one card expected, got {:?}", view.cards);
        };
        assert_eq!(title, "Agent switched");
        assert_eq!(
            text,
            "planner: opus (claude) → sonnet (codex)\nCause: CLI not installed\nReason: claude: command not found"
        );
    }

    /// Result recorded for one action kind, so assertions follow the action
    /// rather than its position in the card.
    fn result_for(
        actions: &[CompletionActionState],
        kind: crate::lean::daemon::SessionActionKind,
    ) -> Option<crate::lean::daemon::SessionActionResult> {
        actions
            .iter()
            .find(|action| action.kind == kind)
            .and_then(|action| action.result.clone())
    }

    #[test]
    fn completion_turn_snapshots_do_not_duplicate_pending_requests() {
        use crate::lean::daemon::SessionActionKind::{ContinueWork, CreatePr};

        for count in [128, 256, 512] {
            let mut view = View::default();
            view.apply(&event(
                1,
                None,
                "session_completed",
                json!({"summary": "Finished"}),
            ));
            view.apply(&event(
                2,
                None,
                "message",
                json!({
                    "author": "user", "seq": 1, "text": "A separate user question"
                }),
            ));
            for message in 2..count + 2 {
                view.apply(&event(
                    message + 1,
                    None,
                    "message",
                    json!({
                        "author": "user", "seq": message, "text": ContinueWork.request_text()
                    }),
                ));
            }
            for _ in 0..count {
                let turn = format!("t{}", view.after);
                for (kind, fields) in [
                    (
                        "turn_queued",
                        json!({"role": "orchestrator", "provider": "codex"}),
                    ),
                    (
                        "turn_started",
                        json!({"role": "orchestrator", "provider": "codex", "comments": []}),
                    ),
                    (
                        "turn_finished",
                        json!({"role": "orchestrator", "status": "done", "prompt_bytes": 100}),
                    ),
                ] {
                    view.apply(&event(view.after + 1, Some(&turn), kind, fields));
                }
            }
            let snapshots = view.session_action_turns.values();
            let retained_entries = snapshots
                .clone()
                .map(|turn| turn.requests.len())
                .sum::<usize>();
            let origin_copies = snapshots
                .flat_map(|turn| turn.requests.values())
                .filter(|origin| origin.is_ok())
                .count();
            let pr_candidates = view.untagged_pr_turns.len();
            println!(
                "{count} requests and turns: {retained_entries} entries, {origin_copies} origin copies, {pr_candidates} PR candidates"
            );
            assert_eq!(
                view.session_action_origins[&ContinueWork].len(),
                count as usize
            );
            assert_eq!(retained_entries, count as usize);
            assert_eq!(origin_copies, 0);
            assert_eq!(pr_candidates, count as usize);

            let result = json!({"status": "succeeded", "summary": "Matched"});
            view.apply(&event(
                view.after + 1,
                Some("tagged"),
                "turn_started",
                json!({
                    "role": "orchestrator", "comments": [], "action_messages": [count + 1]
                }),
            ));
            view.apply(&event(
                view.after + 1,
                Some("tagged"),
                "turn_finished",
                json!({
                    "role": "orchestrator", "status": "done"
                }),
            ));
            let matched = view
                .project_event(
                    &event(
                        view.after + 1,
                        Some("tagged"),
                        "session_action_result",
                        json!({"action": ContinueWork, "result": result}),
                    ),
                    ActionMessageOrigin::Latest,
                )
                .expect("recorded membership settles the matched request");
            assert_eq!(matched.message, count + 1);
            assert_eq!(matched.completion, 1);
        }

        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "session_completed",
            json!({"summary": "Finished"}),
        ));
        view.apply(&event(
            2,
            None,
            "message",
            json!({"author": "user", "seq": 7, "text": CreatePr.request_text()}),
        ));
        view.apply(&event(
            3,
            Some("sole-pr"),
            "turn_started",
            json!({"role": "orchestrator", "provider": "codex", "comments": []}),
        ));
        let matched = view
            .project_event(
                &event(
                    4,
                    None,
                    "session_action_result",
                    json!({"status": "succeeded", "summary": "Matched"}),
                ),
                ActionMessageOrigin::Latest,
            )
            .expect("sole inferred PR origin settles");
        assert_eq!(matched.message, 7);
        assert_eq!(matched.completion, 1);
    }

    #[test]
    fn completed_session_card_preserves_branch_summary_and_action_mapping() {
        let mut view = View::default();
        view.apply(&event(1, None, "session_completed", json!({
            "project":"/repo", "branch":"antislop/session/abc", "summary":"Added completion actions and tests"
        })));
        let TranscriptCard::Completion {
            branch,
            summary,
            actions,
            selected,
            seq,
            ..
        } = &view.cards[0]
        else {
            panic!("expected completion card")
        };
        assert_eq!(branch.as_deref(), Some("antislop/session/abc"));
        assert_eq!(view.session_branch.as_deref(), Some("antislop/session/abc"));
        assert_eq!(summary, "Added completion actions and tests");
        assert_eq!(*seq, 1, "the event sequence orders the card in the queue");
        assert_eq!(
            actions.iter().map(|action| action.kind).collect::<Vec<_>>(),
            [
                crate::lean::daemon::SessionActionKind::ContinueWork,
                crate::lean::daemon::SessionActionKind::CreatePr,
                crate::lean::daemon::SessionActionKind::MergeWithMain,
            ]
        );
        assert_eq!(
            actions[*selected].kind,
            crate::lean::daemon::SessionActionKind::ContinueWork,
            "the highlighted action is the one Enter runs"
        );
    }

    #[test]
    fn completion_action_failures_and_missing_inputs_remain_visible() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "session_completed",
            json!({"branch":"antislop/session/abc", "summary":"Done"}),
        ));
        view.apply(&event(2, None, "session_action_result", json!({"action":"create_pr", "result":{"status":"failed", "details":"gh: authentication failed"}})));
        let TranscriptCard::Completion {
            actions,
            latest_result,
            ..
        } = &view.cards[0]
        else {
            panic!("expected completion card")
        };
        assert_eq!(
            result_for(actions, crate::lean::daemon::SessionActionKind::CreatePr),
            Some(crate::lean::daemon::SessionActionResult::Failed {
                details: "gh: authentication failed".into()
            })
        );
        assert_eq!(
            latest_result.as_deref(),
            Some("Failed: gh: authentication failed")
        );
        view.apply(&event(3, None, "session_action_result", json!({"action":"merge_with_main", "result":{"status":"missing_inputs", "inputs":["local main branch"]}})));
        let TranscriptCard::Completion {
            actions,
            latest_result,
            ..
        } = &view.cards[0]
        else {
            panic!("expected completion card")
        };
        assert_eq!(
            result_for(
                actions,
                crate::lean::daemon::SessionActionKind::MergeWithMain
            ),
            Some(crate::lean::daemon::SessionActionResult::MissingInputs {
                inputs: vec!["local main branch".into()]
            })
        );
        assert_eq!(
            latest_result.as_deref(),
            Some("Missing inputs: local main branch")
        );
    }

    #[test]
    fn live_graph_edits_preserve_agent_history_and_existing_task_state() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "plan_proposed",
            serde_json::json!({"plan":"p","tasks":[
                {"change_kind":"none","id":"implementation","title":"Implement"},
                {"change_kind":"none","id":"security","title":"Security","depends_on":["implementation"]}
            ]}),
        ));
        view.tasks[0].status = "working".into();
        view.tasks[0].round = 2;
        view.agents.insert(
            "worker:implementation".into(),
            Agent {
                provider: "codex".into(),
                turns: 3,
                ..Agent::default()
            },
        );
        view.apply(&event(2,None,"graph_task",serde_json::json!({"plan":"p","id":"extra-uuid","status":"queued","round":0,"spec":{"change_kind":"none","id":"extra","title":"Extra","depends_on":["implementation"]}})));
        view.apply(&event(3,None,"graph_task",serde_json::json!({"plan":"p","id":"security-uuid","status":"queued","round":0,"spec":{"change_kind":"none","id":"security","title":"Security","depends_on":["extra"]}})));
        view.apply(&event(4,None,"graph_updated",serde_json::json!({"plan":"p","text":"Insert extra work before security","revision_token":"new","order":["implementation","extra","security"]})));
        assert_eq!(
            view.tasks
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["implementation", "extra", "security"]
        );
        assert_eq!(view.tasks[0].status, "working");
        assert_eq!(view.tasks[0].round, 2);
        assert_eq!(view.tasks[2].depends_on, ["extra"]);
        assert_eq!(view.agents["worker:implementation"].turns, 3);
        assert_eq!(view.task_rows["extra-uuid"], 1);
        assert_eq!(view.plan_revision_token.as_deref(), Some("new"));
    }

    #[test]
    fn scope_proposals_and_resolution_keep_live_progress_and_agent_history() {
        for accepted in [false, true] {
            let mut view = View::default();
            let contract = json!({"id":"inspect","title":"Inspect","change_kind":"none"});
            view.apply(&event(
                1,
                None,
                "plan_proposed",
                json!({"plan":"p1","tasks":[contract.clone()]}),
            ));
            view.apply(&event(2, None, "task", json!({"id":"inspect","task":"task-uuid","status":"approved","round":3,
                "feedback":{"round":3,"effect":"Verified inputs","coverage":{"total":1,"ok":1},"integration":{"outcome":"approved"}}})));
            view.agents
                .entry("worker:inspect".into())
                .or_default()
                .turns = 4;
            view.mailbox
                .insert("worker:inspect".into(), vec!["Evidence retained".into()]);
            let previous = view.tasks[0].clone();
            let proposed = json!({"id":"extra","title":"Extra","change_kind":"none"});
            view.apply(&event(3, None, "plan_proposed", json!({"plan":"p1","scope_revision":"r1","revision_token":"reviewed-token",
                "document":"Reviewed scope and proposed extra task", "tasks":[contract.clone(),proposed.clone()]})));
            assert!(view.plan_proposed());
            assert_eq!(view.plan_revision_token.as_deref(), Some("reviewed-token"));
            assert_eq!(view.tasks.as_slice(), std::slice::from_ref(&previous));
            assert_eq!(view.agents["worker:inspect"].turns, 4);
            assert_eq!(view.mailbox["worker:inspect"], ["Evidence retained"]);
            view.apply(&event(
                4,
                None,
                "graph_task",
                json!({"plan":"p1","id":"task-uuid","status":"approved","round":3,
                "spec":{"id":"inspect","title":"Inspect inputs","change_kind":"none"}}),
            ));
            assert_eq!(view.tasks[0].effect, previous.effect);
            assert_eq!(view.tasks[0].obligations, previous.obligations);
            let contracts = if accepted {
                vec![contract, proposed]
            } else {
                vec![contract]
            };
            view.apply(&event(
                5,
                None,
                "scope_revision_resolved",
                json!({"plan":"p1","accepted":accepted,
                "revision":1,"document":"Accepted scope","tasks":contracts}),
            ));
            assert!(!view.plan_proposed());
            assert!(view.plan_revision_token.is_none());
            assert_eq!(view.tasks[0], previous);
            assert_eq!(view.agents["worker:inspect"].turns, 4);
            assert_eq!(view.task_rows["task-uuid"], 0);
            assert_eq!(view.tasks.len(), if accepted { 2 } else { 1 });
            if accepted {
                assert_eq!(view.tasks[1].status, "queued");
            }
        }
    }

    #[test]
    fn agent_coordination_stays_in_agent_history_instead_of_chat() {
        let mut view = View::default();
        for (index, author) in [
            crate::lean::REPLAN,
            crate::lean::PLANNER_DRAFT,
            crate::lean::REVISION_REVIEWER,
            PLAN_REVIEWER,
            "requirements-planner",
            "plan-lint",
        ]
        .iter()
        .enumerate()
        {
            let instruction = event(
                index as u64 + 1,
                None,
                "message",
                json!({
                    "author":author,"text":"Internal redraft instructions"
                }),
            );
            view.apply(&instruction);
            assert!(crate::lean::cli::describe(&instruction).is_none());
        }
        assert!(view.messages.is_empty());
        assert!(view.cards.is_empty());
        assert!(view.transcript.is_empty());
        let mail = event(
            7,
            None,
            "mail",
            json!({"id":42,"sender":"orchestrator",
            "recipient":"worker:t1","kind":"instruction","text":"Internal work request"}),
        );
        view.apply(&mail);
        assert!(crate::lean::cli::describe(&mail).is_none());
        view.apply(&event(8, None, "mail_delivered", json!({"ids":[42]})));
        assert!(view.cards.is_empty());
        assert!(view.transcript.is_empty());
        assert_eq!(view.messages[0].state, "delivered");
        assert!(
            view.mailbox["orchestrator"]
                .iter()
                .any(|text| text.contains("Internal work request"))
        );
        view.apply(&event(
            9,
            None,
            "message",
            json!({"author":"orchestrator","text":"Here is the reviewed plan."}),
        ));
        assert_eq!(view.cards.len(), 1);
        assert!(
            matches!(&view.cards[0], TranscriptCard::Message(message) if message.text == "Here is the reviewed plan.")
        );
    }

    #[test]
    fn planning_chat_shows_progress_instead_of_agent_plan_prose() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "session_started",
            json!({"branch":"feature/start"}),
        ));
        view.apply(&event(2, None, "workflow", json!({"phase":"planning"})));
        view.apply(&event(
            3,
            None,
            "message",
            json!({"author":"orchestrator","text":"Internal plan prose"}),
        ));
        view.apply(&event(
            4,
            None,
            "planning_progress",
            json!({"text":"Reviewing the plan"}),
        ));
        assert_eq!(view.session_branch.as_deref(), Some("feature/start"));
        assert!(view.messages.is_empty());
        assert!(
            !view
                .transcript
                .iter()
                .any(|entry| entry.text.contains("Internal plan prose"))
        );
        assert!(view.cards.iter().any(|card| matches!(card, TranscriptCard::System { text, .. } if text == "Reviewing the plan")));
        view.apply(&event(
            5,
            None,
            "workflow",
            json!({"phase":"implementation"}),
        ));
        view.apply(&event(
            6,
            None,
            "message",
            json!({"author":"orchestrator","text":"Implementation result"}),
        ));
        view.apply(&event(
            7,
            None,
            "message",
            json!({"author":"runtime","text":"Internal planning handoff","internal":true}),
        ));
        assert!(
            !view
                .transcript
                .iter()
                .any(|entry| entry.text.contains("Internal planning handoff"))
        );
        assert_eq!(view.messages.len(), 1);
    }

    #[test]
    fn workflow_replay_guides_interview_then_planning_without_task_rows() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "workflow",
            json!({"phase":"interview","summary":""}),
        ));
        assert_eq!(view.stage(), Stage::Interview);
        view.apply(&event(
            2,
            None,
            "workflow",
            json!({"phase":"interview","summary":"Goal and criteria"}),
        ));
        assert!(!view.requirements_summary.is_empty());
        view.apply(&event(
            3,
            None,
            "message",
            json!({"author":"user","text":"Change scope"}),
        ));
        assert!(view.requirements_summary.is_empty());
        view.apply(&event(4, None, "workflow", json!({"phase":"planning"})));
        assert_eq!(view.stage(), Stage::Planning);
    }

    fn staged(statuses: &[&str], activity: bool) -> View {
        let mut view = View::default();
        view.cards.push(TranscriptCard::System {
            sent_at: None,
            title: "t".into(),
            meta: String::new(),
            text: "x".into(),
            tone: crate::lean::tui::Tone::Queued,
        });
        view.tasks = statuses
            .iter()
            .enumerate()
            .map(|(i, status)| TaskRow {
                id: format!("t{i}"),
                status: (*status).into(),
                ..TaskRow::default()
            })
            .collect();
        view.activity = activity.then(|| "working".to_owned());
        view
    }

    #[test]
    fn task_changes_become_short_lines_in_one_progress_card() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "plan_proposed",
            json!({"tasks": [{"change_kind":"none","id": "t1", "title": "Storage"}, {"change_kind":"none","id": "t2", "title": "API"}]}),
        ));
        let task = |seq, id: &str, status: &str, round, reason: Option<&str>| {
            event(
                seq,
                None,
                "task",
                json!({"id": id, "task": format!("u-{id}"), "status": status,
                       "round": round, "reason": reason}),
            )
        };
        for e in [
            task(2, "t1", "queued", 0, None),
            task(3, "t1", "working", 1, None),
            task(4, "t1", "reviewing", 1, None),
            task(5, "t1", "working", 2, None),
            // The same state again says nothing new.
            task(6, "t1", "working", 2, None),
            task(7, "t1", "approved", 2, None),
            task(
                8,
                "t2",
                "needs_user",
                3,
                Some("the reviewer repeated itself"),
            ),
        ] {
            view.apply(&e);
        }
        let progress: Vec<&TranscriptCard> = view
            .cards
            .iter()
            .filter(|c| matches!(c, TranscriptCard::System { title, .. } if title == "Progress"))
            .collect();
        assert_eq!(progress.len(), 1);
        let TranscriptCard::System { text, tone, .. } = progress[0] else {
            unreachable!()
        };
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "↺ t1 Storage: round 2 after the reviewer asked for changes",
                "✓ t1 Storage approved (1/2)",
                "! t2 API needs your decision — the reviewer repeated itself",
            ]
        );
        assert_eq!(*tone, crate::lean::tui::Tone::Waiting);

        // Another card in between starts a new progress card.
        view.cards.push(TranscriptCard::System {
            sent_at: None,
            title: "Notice".into(),
            meta: String::new(),
            text: "x".into(),
            tone: crate::lean::tui::Tone::Queued,
        });
        view.apply(&task(9, "t2", "failed", 3, None));
        let count = view
            .cards
            .iter()
            .filter(|c| matches!(c, TranscriptCard::System { title, .. } if title == "Progress"))
            .count();
        assert_eq!(count, 2);
    }

    #[test]
    fn execution_decision_survives_workflow_replay_and_requires_its_own_answer() {
        let mut view = View {
            requirements_summary: "Approved requirements".into(),
            ..View::default()
        };
        let question = json!({"id":"metadata","context":"Scope decision required","question":"Allow metadata?","options":[{"label":"Allow"},{"label":"Reject"}]});
        view.apply(&event(
            1,
            None,
            "workflow",
            json!({"phase":"implementation"}),
        ));
        view.apply(&event(2, None, "user_decision_requested", question));
        assert!(view.user_decision);
        assert!(view.interview_question.is_some());
        view.apply(&event(
            3,
            None,
            "workflow",
            json!({"phase":"implementation"}),
        ));
        assert!(view.interview_question.is_some());
        view.apply(&event(
            4,
            None,
            "message",
            json!({"author":"user","seq":4,"text":"Interview answer (another)\nAnswer: Allow"}),
        ));
        assert!(view.user_decision);
        view.apply(&event(5, None, "message", json!({"author":"user","seq":5,"text":"Interview answer (metadata)\nQuestion: Allow metadata?\nAnswer: Reject"})));
        assert!(!view.user_decision);
        assert!(view.interview_question.is_none());
        assert_eq!(view.workflow_phase.as_deref(), Some("implementation"));
        assert!(view.tasks.is_empty());
    }

    #[test]
    fn agent_tool_rejections_stay_out_of_live_and_replayed_chat() {
        let technical_error =
            "dependency \"missing\" is not an input; allowed: inventory [task id 123]";
        let start = event(
            1,
            Some("t"),
            "turn_started",
            json!({"role":"orchestrator","provider":"codex"}),
        );
        let rejection = event(
            2,
            Some("t"),
            "agent_tool_rejected",
            json!({"tool":"read_dependency_result","error":technical_error}),
        );

        let mut live = View::default();
        live.apply(&start);
        live.apply(&rejection);
        assert!(live.agents[ORCHESTRATOR].running);
        assert_eq!(live.agents[ORCHESTRATOR].turns, 0);
        assert!(!live.agents[ORCHESTRATOR].activity.contains(technical_error));
        assert!(
            live.transcript
                .iter()
                .all(|entry| !entry.text.contains(technical_error))
        );
        assert!(live.cards.iter().all(|card| !matches!(card,
            TranscriptCard::System { title, text, .. }
                if title == "Agent tool rejected" || text.contains(technical_error)
        )));

        // Reopening the conversation rebuilds the view by applying the same stored event stream.
        let mut replayed = View::default();
        replayed.apply(&start);
        replayed.apply(&rejection);
        assert_eq!(replayed.cards, live.cards);
        assert!(
            replayed
                .transcript
                .iter()
                .all(|entry| !entry.text.contains(technical_error))
        );

        replayed.apply(&event(
            3,
            None,
            "user_decision_requested",
            json!({"id":"scope","context":"Choose a scope","question":"Proceed?","options":[{"label":"Yes"},{"label":"No"}]}),
        ));
        assert!(replayed.user_decision);
        assert!(replayed.cards.iter().any(|card| matches!(card,
            TranscriptCard::System { title, text, .. }
                if title == "Decision required" && text.contains("Proceed?")
        )));

        replayed.apply(&event(
            4,
            Some("approval-turn"),
            "approval_requested",
            json!({"request":"approval-1","role":"worker:inventory","provider":"codex","summary":"Run a command","decider":"user","options":[{"id":"allow","label":"Allow","decision":"allow"}]}),
        ));
        assert_eq!(replayed.approvals.len(), 1);
        assert_eq!(replayed.approvals[0].request, "approval-1");

        replayed.apply(&event(
            5,
            Some("t"),
            "turn_finished",
            json!({"role":"orchestrator","status":"failed","error":"CLI exited with code 1"}),
        ));
        assert!(replayed.cards.iter().any(|card| matches!(card,
            TranscriptCard::System { title, text, tone: super::super::theme::Tone::Failed, .. }
                if title == "Orchestrator" && text.contains("CLI exited with code 1")
        )));
    }

    #[test]
    fn a_users_message_is_sent_then_delivered_then_answered() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "message",
            json!({"author": "user", "text": "hi"}),
        ));
        let states = |view: &View| -> Vec<String> {
            view.cards
                .iter()
                .filter_map(|c| match c {
                    TranscriptCard::Message(m) if m.kind == "user" => Some(m.state.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(states(&view), ["sent"]);
        view.apply(&event(
            2,
            Some("t"),
            "turn_started",
            json!({"role": "orchestrator", "provider": "codex"}),
        ));
        assert_eq!(states(&view), ["delivered"]);
        view.apply(&event(
            3,
            Some("t"),
            "turn_finished",
            json!({"role": "orchestrator", "status": "done"}),
        ));
        assert_eq!(states(&view), ["answered"]);
        assert_eq!(view.messages[0].state, "answered");
    }

    #[test]
    fn plan_comments_stay_drafts_until_they_are_sent_for_review() {
        let mut view = View {
            plan: Some("p1".into()),
            ..View::default()
        };
        let comment = |status: &str, message: u64| {
            json!({"id": 1, "plan_id": "p1", "target": "plan:p1:line:2", "label": "line 2",
                   "text": "remark", "status": status, "message": message})
        };
        view.apply(&event(1, None, "comment", comment("draft", 0)));
        assert_eq!(view.comment_state(1), "draft");
        assert_eq!(view.draft_plan_comments().len(), 1);
        // A draft is not queued for any agent, but it blocks accepting.
        assert!(view.comment_progress.is_empty());
        assert_eq!(view.open_plan_comments().len(), 1);

        view.apply(&event(2, None, "comment", comment("open", 9)));
        assert_eq!(view.comment_state(1), "queued");
        assert!(view.draft_plan_comments().is_empty());
        let states: Vec<&str> = view
            .cards
            .iter()
            .filter_map(|c| match c {
                TranscriptCard::Comment { status, .. } => Some(status.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(states, ["draft", "sent"]);
    }

    #[test]
    fn a_comment_answered_in_words_is_marked_answered_not_addressed() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "comment",
            json!({"id": 4, "plan_id": "p", "target": "plan:p", "label": "plan", "text": "why?",
                   "status": "open", "message": 3}),
        ));
        view.apply(&event(
            2,
            Some("c"),
            "turn_started",
            json!({"role": "comment-orchestrator", "provider": "codex", "comments": [4]}),
        ));
        view.apply(&event(
            3,
            Some("c"),
            "turn_finished",
            json!({"role": "comment-orchestrator", "status": "done"}),
        ));
        assert_eq!(view.comment_state(4), "open");
        view.apply(&event(4, None, "comment_replied", json!({"comments": [4]})));
        assert_eq!(view.comment_state(4), "answered");

        view.apply(&event(
            5,
            Some("c2"),
            "comment_forwarded",
            json!({"comments": [4]}),
        ));
        view.apply(&event(
            6,
            Some("p"),
            "turn_started",
            json!({"role": "planner", "provider": "codex", "comments": [4]}),
        ));
        view.apply(&event(
            7,
            Some("p"),
            "turn_finished",
            json!({"role": "planner", "status": "done"}),
        ));
        assert_eq!(view.comment_state(4), "forwarded");
        assert_eq!(view.comments[&4].status, "open");
    }

    #[test]
    fn planner_turns_keep_their_own_agent_and_status() {
        let mut view = View::default();
        view.apply(&event(
            1,
            Some("o"),
            "turn_started",
            json!({"role":"orchestrator","provider":"codex"}),
        ));
        view.apply(&event(
            2,
            Some("p"),
            "turn_started",
            json!({"role":"planner","provider":"codex"}),
        ));
        assert!(view.agents["planner"].running);
        assert!(view.agents["orchestrator"].running);
        assert!(
            view.progress()
                .iter()
                .any(|line| line.starts_with("planner:"))
        );
        view.apply(&event(
            3,
            Some("p"),
            "turn_finished",
            json!({"role":"planner","status":"done"}),
        ));
        assert!(!view.agents["planner"].running);
        assert!(view.agents["orchestrator"].running);
        assert_eq!(View::mail_key("planner"), "planner");
    }

    #[test]
    fn the_fallback_for_parallel_tasks_follows_chains_of_dependencies() {
        let mut view = View::default();
        // t3 depends on t2 which depends on t1: none of them can overlap.
        // t4 is free of all of them.
        view.apply(&event(
            1,
            None,
            "plan_proposed",
            json!({"tasks": [
                {"id": "t1", "change_kind":"none"}, {"id": "t2", "change_kind":"none", "depends_on": ["t1"]},
                {"id": "t3", "change_kind":"none", "depends_on": ["t2"]}, {"id": "t4", "change_kind":"none"}]}),
        ));
        let peers =
            |id: &str| -> Vec<String> { view.task_by_id(id).unwrap().parallel_with.clone() };
        assert_eq!(peers("t1"), ["t4"]);
        assert_eq!(peers("t3"), ["t4"]);
        assert_eq!(peers("t4"), ["t1", "t2", "t3"]);
    }

    #[test]
    fn mail_for_the_reviewers_stays_with_the_reviewers() {
        assert_eq!(View::mail_key("plan-reviewer"), "plan-reviewer");
        assert_eq!(View::mail_key("auditor"), "auditor");
        assert_eq!(View::mail_key("runtime"), "runtime");
        assert_eq!(
            View::mail_key("comment-orchestrator"),
            "comment-orchestrator"
        );
        assert_eq!(View::mail_key("t1"), "worker:t1");
        assert_eq!(View::mail_key("t1/reviewer"), "reviewer:t1");
    }

    #[test]
    fn workflow_stages_cover_planning_execution_and_replanning() {
        assert_eq!(View::default().stage(), Stage::Fresh);
        for (statuses, activity, stage) in [
            (vec![], false, Stage::Interview),
            (vec![], true, Stage::Interview),
            (vec!["proposed"], false, Stage::Review),
            (vec!["working", "queued"], true, Stage::Executing),
            // A rejected plan returns to planning.
            (vec!["cancelled"], true, Stage::Planning),
            (vec!["cancelled"], false, Stage::Blocked),
            (vec!["approved", "needs_user"], false, Stage::Blocked),
            (vec!["approved"], false, Stage::Done),
            // The orchestrator reporting on a finished plan keeps the graph.
            (vec!["approved"], true, Stage::Done),
        ] {
            let view = staged(&statuses, activity);
            assert_eq!(view.stage(), stage, "{statuses:?} {activity}");
        }
    }

    #[test]
    fn plan_projection_preserves_optional_and_empty_summaries() {
        for summary in [
            Value::Null,
            json!(" \n\t "),
            json!("\x1b[31m\x1b[0m"),
            json!("Improve storage."),
        ] {
            let mut view = View::default();
            view.apply(&event(
                1,
                None,
                "plan_proposed",
                json!({"tasks": [{"change_kind":"none",
                    "id": "t1", "title": "Storage", "summary": summary, "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Full goal",
                    "reviewer": {"summary": summary, "focus": "Full focus", "risks": ["Data loss"]}
                }]}),
            ));
            // Summaries arrive sanitized: blank and escape-only values
            // fold to an empty line, which the views read as not written.
            let expected = summary.as_str().map(clean_line);
            assert_eq!(view.tasks[0].summary, expected);
            assert_eq!(view.tasks[0].reviewer_summary, expected);
            assert_eq!(view.tasks[0].goal, "Full goal");
            assert_eq!(view.tasks[0].focus, "Full focus");
            assert_eq!(view.tasks[0].risks, ["Data loss"]);
        }
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "plan_proposed",
            json!({"tasks": [{"id": "t1", "change_kind":"none"}]}),
        ));
        assert!(view.tasks[0].summary.is_none());
        assert!(view.tasks[0].reviewer_summary.is_none());
    }

    #[test]
    fn the_view_follows_a_conversation_and_its_tasks() {
        let mut view = View::default();
        for event in [
            event(
                1,
                None,
                "message",
                json!({"author": "user", "text": "analysis"}),
            ),
            event(
                2,
                Some("o1"),
                "turn_started",
                json!({"role": "orchestrator", "provider": "codex"}),
            ),
            event(
                4,
                None,
                "plan_proposed",
                json!({"tasks": [{"id": "t1", "title": "Store", "change_kind": "none"}]}),
            ),
            event(
                5,
                None,
                "task",
                json!({"change_kind":"none","id": "t1", "task": "uuid1", "title": "Store", "status": "working", "round": 1}),
            ),
            event(
                6,
                Some("w1"),
                "turn_started",
                json!({"role": "worker:uuid1", "provider": "agy"}),
            ),
        ] {
            view.apply(&event);
        }
        assert_eq!(view.after, 6);
        assert_eq!(
            view.activity.as_deref(),
            Some("orchestrator (codex) is working…")
        );
        assert_eq!(view.tasks[0].status, "working");
        assert_eq!(view.tasks[0].activity, "worker (agy)");
        assert!(!view.plan_proposed());
        view.apply(&event(
            8,
            Some("o1"),
            "turn_finished",
            json!({"status": "failed", "error": "limit"}),
        ));
        assert_eq!(view.activity, None);
        assert!(view.transcript.last().unwrap().text.contains("limit"));
    }

    #[test]
    fn reviews_and_audits_are_shown_with_their_findings() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "plan_proposed",
            json!({"plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "A"}],
                   "review": {"approved": false, "error": "login required"},
                   "automatic": false, "waiting": "the plan reviewer did not approve this plan"}),
        ));
        view.apply(&event(
            2,
            None,
            "audit",
            json!({"plan": "p1", "approved": false,
                   "findings": [{"severity": "high", "issue": "README missing"}]}),
        ));
        let text: Vec<&str> = view
            .transcript
            .iter()
            .map(|entry| entry.text.as_str())
            .collect();
        assert!(text.contains(&"⚠ plan reviewer failed: login required"));
        assert!(
            text.iter()
                .any(|line| line.contains("Plan review failed: login required"))
        );
        assert!(text.contains(&"⚠ audit: issues found"));
        assert!(text.contains(&"  - [high] README missing"));
        assert!(view.plan_proposed());
    }

    #[test]
    fn messages_to_agents_show_their_delivery() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "mail",
            json!({"id": 7, "sender": "user", "recipient": "t2", "kind": "user_instruction", "text": "use UTF-8"}),
        ));
        view.apply(&event(
            2,
            None,
            "mail",
            json!({"id": 8, "sender": "user", "recipient": "orchestrator", "kind": "copy", "text": "x"}),
        ));
        view.apply(&event(
            3,
            Some("turn"),
            "mail_delivered",
            json!({"ids": [7, 8]}),
        ));
        let text: Vec<&str> = view
            .transcript
            .iter()
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(
            text,
            [
                "✉ You → t2 (user_instruction): use UTF-8 · waiting for recipient's next turn",
                "✓ t2 received message"
            ]
        );
    }

    #[test]
    fn wrapping_breaks_words_and_long_runs() {
        assert_eq!(wrap("cat on mat", 7), ["cat on ", "mat"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(clean("a\u{1b}[31mb\tc"), "ab    c");
        assert_eq!(wrap("a\u{1b}]0;x\u{7}b", 10), ["ab"]);
    }

    #[test]
    fn messages_and_cards_are_stored_structurally_with_actual_states() {
        let mut view = View::default();
        view.apply(&event(
            1,
            None,
            "message",
            json!({"author": "user", "text": "start"}),
        ));
        assert_eq!(view.messages.len(), 1);
        assert_eq!(view.messages[0].sender, "You");
        assert_eq!(view.messages[0].target, "orchestrator");
        assert_eq!(view.messages[0].state, "sent");

        view.apply(&event(
            2,
            None,
            "mail",
            json!({"id": 101, "sender": "user", "recipient": "t1", "kind": "instruction", "text": "do it"}),
        ));
        assert_eq!(view.messages.len(), 2);
        assert_eq!(view.messages[1].id, "101");
        assert_eq!(view.messages[1].state, "waiting for turn");

        view.apply(&event(
            3,
            Some("turn"),
            "mail_delivered",
            json!({"ids": [101]}),
        ));
        assert_eq!(view.messages[1].state, "delivered");
        if let TranscriptCard::Message(msg) = &view.cards[1] {
            assert_eq!(msg.state, "delivered");
        } else {
            panic!("Expected message card");
        }
    }

    #[test]
    fn agents_keep_their_sessions_and_messages_between_them() {
        let mut view = View::default();
        for event in [
            event(
                1,
                None,
                "plan_proposed",
                json!({"plan": "p", "tasks": [{"change_kind":"none","id": "t1", "title": "A"}, {"change_kind":"none","id": "t2", "title": "B", "depends_on": ["t1"]}]}),
            ),
            event(
                2,
                None,
                "task",
                json!({"id": "t1", "task": "u1", "status": "reviewing", "round": 1}),
            ),
            event(
                3,
                Some("v1"),
                "turn_started",
                json!({"role": "reviewer:u1", "provider": "agy"}),
            ),
            event(
                5,
                None,
                "mail",
                json!({"id": 1, "sender": "t1/reviewer", "recipient": "t2", "kind": "finding", "text": "x"}),
            ),
            event(
                6,
                None,
                "audit",
                json!({"plan": "p", "approved": true, "findings": []}),
            ),
        ] {
            view.apply(&event);
        }
        assert_eq!(view.tasks[1].depends_on, ["t1"]);
        let reviewer = &view.agents["reviewer:t1"];
        assert!(reviewer.running);
        assert_eq!(reviewer.provider, "agy");
        let link = &view.links[&("reviewer:t1".to_owned(), "worker:t2".to_owned())];
        assert_eq!(link.count, 1);
        assert_eq!(view.mailbox["worker:t2"], ["t1/reviewer → t2 (finding): x"]);
        assert_eq!(view.reviews[AUDITOR], ["✓ auditor: no issues"]);
        assert_eq!(view.progress(), ["t1 reviewing: reviewer (agy)"]);
    }

    #[test]
    fn admin_progress_names_a_starting_turn_as_no_activity_yet() {
        let mut view = View::default();
        view.agents.insert(
            PLAN_REVIEWER.into(),
            Agent {
                running: true,
                activity: "starting turn".into(),
                ..Agent::default()
            },
        );
        // The shared rule (taskinfo::doing) says the placeholder is not
        // work: the step is named, and its doing stays an honest "…".
        assert_eq!(view.progress(), ["plan reviewer: …"]);
        view.agents.insert(
            AUDITOR.into(),
            Agent {
                running: true,
                activity: "auditing  two  plans".into(),
                ..Agent::default()
            },
        );
        assert_eq!(
            view.progress(),
            ["plan reviewer: …", "auditor: auditing two plans"],
            "live activity is one normalized line, like every other view"
        );
        // A stopped turn never shows as live activity either.
        if let Some(auditor) = view.agents.get_mut(AUDITOR) {
            auditor.running = false;
        }
        assert_eq!(view.progress(), ["plan reviewer: …"]);
    }

    #[test]
    fn the_run_is_in_audit_while_the_requirements_audit_runs_after_the_tasks() {
        let mut view = View::default();
        view.tasks.push(TaskRow {
            id: "t1".into(),
            status: "approved".into(),
            ..TaskRow::default()
        });
        assert_eq!(view.stage(), Stage::Done);
        {
            let role = AUDITOR;
            view.agents.insert(
                role.into(),
                Agent {
                    running: true,
                    ..Agent::default()
                },
            );
            assert_eq!(view.stage(), Stage::Audit, "{role}");
            view.agents.clear();
        }
    }

    #[test]
    fn comments_are_listed_on_their_element_and_marked_stale_on_a_new_plan() {
        let mut view = View::default();
        let plan = |seq, id: &str| {
            event(
                seq,
                None,
                "plan_proposed",
                json!({"plan": id, "tasks": [{"change_kind":"none","id": "t1", "title": "A"}]}),
            )
        };
        view.apply(&plan(1, "p1"));
        view.apply(&event(
            2,
            None,
            "message",
            json!({"author": "user", "text": "[user comment #1 on the worker of task t1] x"}),
        ));
        for (seq, id, target, status) in [
            (3, 1, "worker:t1", "open"),
            (4, 2, "diff:t1:src/a.rs:3", "open"),
            (5, 3, "reviewer:t1", "open"),
            (6, 3, "reviewer:t1", "deleted"),
        ] {
            view.apply(&event(
                seq,
                None,
                "comment",
                json!({"id": id, "plan_id": "p1", "target": target, "label": "l", "text": "x",
                       "status": status, "message": 2}),
            ));
        }
        let ids = |key| -> Vec<u64> { view.comments_on(key).iter().map(|c| c.id).collect() };
        assert_eq!(
            ids("worker:t1"),
            [2, 1],
            "a diff's comments count for its worker"
        );
        assert!(ids("reviewer:t1").is_empty());
        let text: Vec<&str> = view.transcript[2..]
            .iter()
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(
            text,
            [
                "✎ #1 to t1 worker: x",
                "✎ #2 to t1 diff src/a.rs:3: x",
                "✎ #3 to t1 reviewer: x",
                "✎ #3 deleted"
            ],
            "the comment's message is not shown twice"
        );
        assert!(!view.stale(&view.comments[&1]));
        view.apply(&plan(7, "p2"));
        assert!(view.stale(&view.comments[&1]));
    }

    #[test]
    fn shared_worker_node_aggregates_comments_from_both_roles() {
        let mut view = View::default();
        for (id, target) in [
            (1, "worker:t1"),
            (2, "reviewer:t1"),
            (3, "diff:t1:src/a.rs:1"),
            (4, "check:t1:V01"),
            (5, "check:t10:V01"),
        ] {
            view.apply(&event(
                id,
                None,
                "comment",
                json!({"id":id,"target":target,"text":"evidence","status":"open"}),
            ));
        }
        let ids: Vec<_> = view
            .comments_on("worker:t1")
            .iter()
            .map(|comment| comment.id)
            .collect();
        assert_eq!(ids, [4, 3, 2, 1]);
        let ids: Vec<_> = view
            .comments_on("reviewer:t1")
            .iter()
            .map(|comment| comment.id)
            .collect();
        assert_eq!(
            ids,
            [4, 2],
            "legacy reviewer addresses keep their role-specific meaning"
        );
    }

    #[test]
    fn session_time_unions_parallel_turns_and_replays_without_idle_gaps_or_duplicates() {
        let timeline = [
            ("a", "turn_started", 1_000, 1_000, 0),
            ("b", "turn_started", 2_000, 3_000, 2_000),
            ("a", "turn_finished", 4_000, 5_000, 4_000),
            ("b", "turn_finished", 7_000, 19_000, 6_000),
            ("c", "turn_started", 20_000, 21_000, 7_000),
            ("c", "turn_finished", 23_000, 99_000, 9_000),
        ];
        let mut live = View::default();
        let mut replay = View::default();
        for (index, (turn, kind, timestamp, now, expected)) in timeline.into_iter().enumerate() {
            let mut recorded = event(
                index as u64 + 1,
                Some(turn),
                kind,
                json!({"role": format!("worker:{turn}"), "status":"done"}),
            );
            recorded["created_ms"] = json!(timestamp);
            live.apply(&recorded);
            assert_eq!(live.session_time.elapsed_ms(now), expected);
            replay.apply(&recorded);
            // Repeated delivery must not reopen a finished interval or count it twice.
            live.apply(&recorded);
            assert_eq!(live.session_time.elapsed_ms(now), expected);
        }
        assert_eq!(replay.session_time.elapsed_ms(999_000), 9_000);
        let mut stale = event(1, Some("a"), "turn_started", json!({"role":"worker:a"}));
        stale["created_ms"] = json!(1_000);
        live.apply(&stale);
        assert_eq!(live.session_time.elapsed_ms(999_000), 9_000);
        assert_eq!(View::default().session_time.elapsed_ms(999_000), 0);
    }

    #[test]
    fn session_time_ignores_unknown_starts_and_clamps_backwards_timestamps() {
        let mut view = View::default();
        view.apply(&event(
            1,
            Some("unknown"),
            "turn_started",
            json!({"role":"orchestrator"}),
        ));
        for (seq, turn, kind, timestamp) in [
            (2, "unknown", "turn_finished", 5_000),
            (3, "known", "turn_started", 10_000),
            (4, "known", "turn_finished", 9_000),
        ] {
            let mut recorded = event(
                seq,
                Some(turn),
                kind,
                json!({"role":"orchestrator", "status":"interrupted"}),
            );
            recorded["created_ms"] = json!(timestamp);
            view.apply(&recorded);
        }
        assert_eq!(view.session_time.elapsed_ms(99_000), 0);
    }

    #[test]
    fn turn_times_add_up_only_when_known() {
        let mut view = View::default();
        let at = |seq, id: &str, kind: &str, ms: i64| {
            let mut event = event(
                seq,
                Some(id),
                kind,
                json!({"role": "worker:uuid1", "status": "done"}),
            );
            event["created_ms"] = json!(ms);
            event
        };
        for event in [
            at(1, "a", "turn_started", 0),
            at(2, "a", "turn_finished", 5_000),
            at(3, "b", "turn_started", 10_000),
            at(4, "b", "turn_finished", 85_000),
        ] {
            view.apply(&event);
        }
        let agent = view.agents.values().next().unwrap();
        assert_eq!(agent.turns, 2);
        assert_eq!((agent.busy_ms, agent.last_ms), (75_000, Some(75_000)));
        assert_eq!(duration(agent.busy_ms), "1 min 15 s");
    }

    #[test]
    fn token_use_is_unknown_because_an_interactive_cli_reports_none() {
        let mut view = View::default();
        for event in [
            event(
                1,
                Some("a"),
                "turn_started",
                json!({"role": "worker:uuid1", "provider": "codex"}),
            ),
            event(2, Some("a"), "turn_finished", json!({"status": "done"})),
        ] {
            view.apply(&event);
        }
        let agent = view.agents.values().next().unwrap();
        assert_eq!(agent.turns, 1);
        assert_eq!(agent.tokens(), "unavailable (CLI did not report them)");
    }

    #[test]
    fn token_use_is_estimated_from_prompt_and_answer_sizes_when_the_cli_reports_none() {
        let mut view = View::default();
        for (seq, role, prompt, answer) in [
            (1, "worker:uuid1", 4000, 2000),
            (3, "reviewer:uuid1", 8000, 401),
        ] {
            view.apply(&event(
                seq,
                Some("a"),
                "turn_started",
                json!({"role": role}),
            ));
            view.apply(&event(
                seq + 1,
                Some("a"),
                "turn_finished",
                json!({"role": role, "status": "done", "prompt_bytes": prompt, "answer_bytes": answer}),
            ));
        }
        let worker = &view.agents["worker:uuid1"];
        assert!(worker.tokens().starts_with("estimated ~1000 in / ~500 out"));
        assert_eq!(
            worker.usage().short().as_deref(),
            Some("~1.0k in / ~500 out (estimated)")
        );
        assert_eq!(
            Usage::total(view.agents.values()).short().as_deref(),
            Some("~3.0k in / ~601 out (estimated)")
        );
    }

    #[test]
    fn ac_resp_03_minimum_terminal_guard() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        // Terminal size 11x4 is smaller than 12x5 guard floor
        let backend = TestBackend::new(11, 4);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut guard_triggered = false;
        terminal
            .draw(|frame| {
                guard_triggered = draw_min_term_guard(frame, frame.area());
            })
            .unwrap();
        assert!(guard_triggered);
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
        let norm = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(norm.contains("Terminal too small (min. 12x5 required)"));

        // Terminal size 12x5 meets minimum guard
        let backend = TestBackend::new(12, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let mut guard_triggered_ok = false;
        terminal
            .draw(|frame| {
                guard_triggered_ok = draw_min_term_guard(frame, frame.area());
            })
            .unwrap();
        assert!(!guard_triggered_ok);
    }

    #[test]
    fn main_footer_hints_prioritized_by_width() {
        // Chat hints
        let wide = main_footer_hint(PanelFocus::Chat, false, false, None, 120);
        assert!(wide.contains("i type"));
        assert!(wide.contains("? help"));

        let medium = main_footer_hint(PanelFocus::Chat, false, false, None, 80);
        assert!(medium.contains(": actions"));

        let narrow = main_footer_hint(PanelFocus::Chat, false, false, None, 55);
        assert!(narrow.contains("i type") && narrow.contains(": actions"));
        assert!(!narrow.contains("? help"));

        // Graph hints
        let graph_wide = main_footer_hint(PanelFocus::Graph, false, false, None, 120);
        assert!(graph_wide.contains("arrows select"));
        assert!(graph_wide.contains("v diff"));

        let graph_narrow = main_footer_hint(PanelFocus::Graph, false, false, None, 55);
        assert!(graph_narrow.contains("i type") && graph_narrow.contains(": actions"));
    }
}
