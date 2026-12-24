use super::super::*;
use crate::lean::AttentionKind;
use std::collections::HashMap;
use std::path::PathBuf;

/// The outcome of landing; the error says why the jump was cancelled.
type Landing<T = ()> = std::result::Result<T, String>;

const GONE: &str = "Attention item is already resolved or no longer present.";
const SUPERSEDED: &str = "Attention item was superseded by a newer state; jump cancelled.";

/// A pending attention jump waiting for destination history replay to reach
/// the target's actual arrival sequence (or coherent replay completion for
/// legacy eventless records) before revalidating and landing.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean::tui) struct PendingAttentionLanding {
    pub key: attention::AttentionKey,
    pub owner: PathBuf,
    pub generation: u64,
    pub plan: Option<String>,
    pub task: Option<String>,
    pub role: Option<String>,
    pub kind: AttentionKind,
    pub identity: String,
    pub arrival_seq: u64,
    pub status: String,
    pub reason: Option<String>,
    pub navigation_revision: u64,
    pub replay_observed: bool,
}

/// What the latest attention jump left behind, so the user can return to it.
pub(in crate::lean::tui) struct AttentionReturn {
    pub conversation: ConversationKey,
    pub owner: Option<PathBuf>,
    /// Conversations a landing covered, as they were just before it.
    pub suspended: HashMap<ConversationKey, ConversationState>,
    pub plan_history: Option<planhistory::Browser>,
    pub picker: Option<Picker>,
    pub help: Option<Help>,
    pub help_scroll: usize,
    pub config_editor_visible: bool,
    pub prompt_focus: decision_queue::PromptFocus,
    pub selected_decision: Option<decision_queue::QueueId>,
}

impl App {
    /// Single jump entry point for jumping to an attention item by its
    /// attention-model identity. Never initiates a jump from native terminal
    /// input, saves source state before switching clients, and binds pending
    /// landing to the destination's replay generation and identity.
    pub fn jump_to_attention(&mut self, key: &attention::AttentionKey) -> Landing {
        if self.native_focused() {
            return Err("Exit native terminal input before jumping to an attention item.".into());
        }
        let Some(record) = self.attention.get(key) else {
            self.pending_attention_landing = None;
            let msg = format!(
                "Attention item for {} is already resolved or no longer present.",
                key.conversation.conversation
            );
            self.notice = Some(msg.clone());
            return Err(msg);
        };

        let mut origin = self.capture_attention_return();
        let origin_key = origin.conversation.clone();
        let target_key = ConversationKey::new(
            &record.key.conversation.daemon,
            &record.key.conversation.conversation,
        );
        let same_conversation_and_owner = if self.projects.is_empty() {
            target_key == origin_key
        } else {
            target_key == origin_key
                && self.project_index(&record.owner) == Some(self.active_project)
        };

        // Clear any prior pending jump before switching so the switch itself
        // does not emit a spurious cancellation notice for the new jump.
        self.pending_attention_landing = None;

        let same_client = same_conversation_and_owner
            || (self.projects.is_empty() && target_key.daemon == self.daemon_key());
        let switch_result = if !same_client {
            self.switch_to_attention(&record)
        } else if self.refuse_pending_deletion(&target_key) {
            Err(self.notice.clone().unwrap_or_default())
        } else {
            if !same_conversation_and_owner {
                self.open(target_key.conversation.clone());
            }
            Ok(())
        };
        if let Err(error) = switch_result {
            self.picker = origin.picker.take();
            self.plan_history = origin.plan_history.take();
            return Err(error);
        }

        // Input handlers compare this revision, so the jump is not taken for
        // a later navigation by the very key or click that started it.
        self.navigation_revision = self.navigation_revision.wrapping_add(1);
        if let Some(previous) = self.attention_return.replace(origin) {
            self.resume_suspended(previous.suspended);
        }
        self.pending_attention_landing = Some(PendingAttentionLanding {
            key: record.key.clone(),
            owner: record.owner.clone(),
            generation: self.generation,
            plan: record.item.plan.clone(),
            task: record.item.task.clone(),
            role: record.item.role.clone(),
            kind: record.item.kind,
            identity: record.item.identity.clone(),
            arrival_seq: record.item.arrival_seq,
            status: record.item.status.clone(),
            reason: record.item.reason.clone(),
            navigation_revision: self.navigation_revision,
            replay_observed: same_conversation_and_owner
                && self.view.after > 0
                && !self.history_replay_pending(),
        });

        self.try_complete_attention_landing();
        Ok(())
    }

    /// Returns to the conversation the latest jump left, with its search
    /// queries, history/detail state and overlays. The composer and requests
    /// keep whatever happened to them since.
    pub fn return_from_attention_jump(&mut self) -> bool {
        if self.native_focused() {
            return false;
        }
        let Some(mut origin) = self.attention_return.take() else {
            return false;
        };
        self.pending_attention_landing = None;
        let same_conversation_and_owner = origin.conversation == self.active_conversation_key()
            && (self.projects.is_empty()
                || origin
                    .owner
                    .as_deref()
                    .is_none_or(|path| self.project_index(path) == Some(self.active_project)));
        if !same_conversation_and_owner
            && self
                .switch_to_conversation(&origin.conversation, origin.owner.as_deref())
                .is_err()
        {
            self.attention_return = Some(origin);
            return false;
        }
        if let Some(state) = origin.suspended.remove(&origin.conversation) {
            state.restore_view(self);
        }
        self.resume_suspended(origin.suspended);
        self.plan_history = origin.plan_history;
        self.picker = origin.picker;
        self.help = origin.help;
        self.help_scroll = origin.help_scroll;
        if let Some(editor) = self.config_editor.as_mut() {
            editor.visible = origin.config_editor_visible;
        }
        self.prompt_focus = origin.prompt_focus;
        let active = self.active_conversation_key();
        match origin.selected_decision {
            Some(id) => {
                self.selected_decisions.insert(active, id);
            }
            None => {
                self.selected_decisions.remove(&active);
            }
        }
        true
    }

    pub fn can_return_from_attention_jump(&self) -> bool {
        self.attention_return.is_some()
    }

    /// Drops what a jump kept about a deleted conversation.
    pub(in crate::lean::tui) fn forget_attention_jump(&mut self, deleted: &ConversationKey) {
        self.pending_attention_landing
            .take_if(|pending| pending.key.conversation == *deleted);
        self.attention_return
            .take_if(|origin| origin.conversation == *deleted);
        if let Some(origin) = self.attention_return.as_mut() {
            origin.suspended.remove(deleted);
        }
    }

    pub fn has_pending_attention_landing(&self) -> bool {
        self.pending_attention_landing.is_some()
    }

    pub(in crate::lean::tui) fn mark_attention_replay_observed(
        &mut self,
        conversation: &ConversationKey,
        generation: u64,
    ) {
        if let Some(pending) = self.pending_attention_landing.as_mut()
            && pending.key.conversation == *conversation
            && pending.generation == generation
        {
            pending.replay_observed = true;
        }
    }

    pub(in crate::lean::tui) fn cancel_superseded_attention_landing(&mut self) {
        if self
            .pending_attention_landing
            .as_ref()
            .is_some_and(|pending| pending.navigation_revision != self.navigation_revision)
        {
            self.pending_attention_landing = None;
            self.notice = Some("Pending attention jump cancelled after navigation.".into());
        }
    }

    pub(in crate::lean::tui) fn cancel_pending_attention_on_switch(&mut self) {
        if self.pending_attention_landing.take().is_some() {
            self.notice = Some("Pending attention jump cancelled after switching sessions.".into());
        }
    }

    /// Revalidate and complete a pending attention landing once destination
    /// history has caught up, or cancel it with a visible notice if stale,
    /// resolved, or superseded.
    pub(in crate::lean::tui) fn try_complete_attention_landing(&mut self) {
        let Some(pending) = self.pending_attention_landing.as_ref() else {
            return;
        };
        if self.active_conversation_key() != pending.key.conversation
            || self.generation != pending.generation
            || self.navigation_revision != pending.navigation_revision
            || (!self.projects.is_empty()
                && self.project_index(&pending.owner) != Some(self.active_project))
        {
            self.pending_attention_landing = None;
            self.notice = Some("Pending attention jump cancelled after navigation.".into());
            return;
        }

        let current = self.attention.get(&pending.key);
        let stale_daemon = self
            .attention
            .stale(&pending.key.conversation.daemon)
            .is_some();
        match &current {
            None if !stale_daemon => {
                self.cancel_attention_landing(GONE.into());
                return;
            }
            Some(record) if !record_matches_pending(record, pending) => {
                self.cancel_attention_landing(SUPERSEDED.into());
                return;
            }
            _ => {}
        }

        if self.history_replay_pending() {
            return;
        }
        if pending.arrival_seq > 0 {
            if self.view.after < pending.arrival_seq {
                return;
            }
        } else if !pending.replay_observed {
            return;
        }

        // The daemon's current words, not those from when the jump started.
        let Some(current) = current else {
            self.cancel_attention_landing(GONE.into());
            return;
        };
        let mut pending = self.pending_attention_landing.take().unwrap();
        pending.status = current.item.status;
        pending.reason = current.item.reason;
        if let Err(notice) = self.land_attention(&pending) {
            self.cancel_attention_landing(notice);
        }
    }

    /// Ends a jump that found nothing to land on. Within one conversation it
    /// covered nothing either, so what it closed at the start reopens at once;
    /// after a switch it stays with the return.
    fn cancel_attention_landing(&mut self, notice: String) {
        self.pending_attention_landing = None;
        self.notice = Some(notice);
        let active = self.active_conversation_key();
        if let Some(origin) = self
            .attention_return
            .take_if(|origin| origin.conversation == active && origin.suspended.is_empty())
        {
            self.picker = self.picker.take().or(origin.picker);
            self.plan_history = self.plan_history.take().or(origin.plan_history);
        }
    }

    /// Keeps the full reasons of the active conversation's stopped tasks and
    /// session roles with its view, whose events carry only a bounded line or, for work a
    /// restart cut off, none at all.
    pub(in crate::lean::tui) fn sync_stop_reasons(&mut self) {
        let active = self.active_conversation_key();
        self.view.stop_reasons = self
            .attention
            .items_of(&active)
            .filter_map(|item| {
                let stopped = match item.kind {
                    AttentionKind::TaskStop => item.task.as_ref(),
                    AttentionKind::SessionStop => item.role.as_ref(),
                    _ => None,
                };
                stopped.cloned().zip(item.reason.as_deref())
            })
            .filter(|(_, reason)| !reason.trim().is_empty())
            .map(|(stopped, reason)| (stopped, view::clean(reason)))
            .collect();
    }

    fn capture_attention_return(&mut self) -> AttentionReturn {
        self.remember_workbench();
        let conversation = self.active_conversation_key();
        let owner = self
            .projects
            .get(self.active_project)
            .map(|project| project.path.clone())
            .or_else(|| self.conversation_owner(&conversation));
        AttentionReturn {
            conversation: conversation.clone(),
            owner,
            suspended: Default::default(),
            plan_history: self.plan_history.take(),
            picker: self.picker.take(),
            help: self.help,
            help_scroll: self.help_scroll,
            config_editor_visible: self
                .config_editor
                .as_ref()
                .is_some_and(|editor| editor.visible),
            prompt_focus: self.prompt_focus,
            selected_decision: self.selected_decisions.get(&conversation).cloned(),
        }
    }

    /// Puts overlays a landing closed back into their conversations, unless
    /// something newer took their place.
    fn resume_suspended(&mut self, suspended: HashMap<ConversationKey, ConversationState>) {
        let active = self.active_conversation_key();
        for (key, saved) in suspended {
            if key == active {
                let mut state = ConversationState::capture(self);
                state.resume_overlays(saved);
                state.restore(self);
            } else if let Some(state) = self.conversation_states.get_mut(&key) {
                state.resume_overlays(saved);
            }
        }
    }

    /// Clears the way for a landing, keeping what it covers for the return.
    pub(in crate::lean::tui) fn suspend_overlays_for_landing(&mut self) {
        let active = self.active_conversation_key();
        let state = ConversationState::capture(self);
        if let Some(origin) = self.attention_return.as_mut() {
            origin.suspended.insert(active, state);
        }
        if let Some(editor) = self.editor.take().filter(|editor| !editor.input.is_empty()) {
            self.save_comment_editor(editor);
        }
        self.help = None;
        self.picker = None;
        self.plan_history = None;
        if let Some(editor) = self.config_editor.as_mut() {
            editor.visible = false;
        }
        self.flow_editor = None;
        self.graph_filters = None;
        self.recovery_consent = None;
        self.unblock = None;
        self.plan_view = None;
        self.diff = None;
    }

    fn land_attention(&mut self, pending: &PendingAttentionLanding) -> Landing {
        let landed = match pending.kind {
            AttentionKind::Approval => self.land_approval(pending),
            AttentionKind::UserDecision
            | AttentionKind::InterviewQuestion
            | AttentionKind::ScopeConfirmation => self.land_question(pending),
            AttentionKind::SessionCompletion => self.land_completion(pending),
            AttentionKind::SessionStop => self.land_session_stop(pending),
            AttentionKind::TaskStop => return self.land_task_stop(pending),
            AttentionKind::AgentQuestion => return self.land_agent_question(pending),
        };
        landed.then_some(()).ok_or_else(|| GONE.into())
    }

    fn land_approval(&mut self, pending: &PendingAttentionLanding) -> bool {
        let Some(request) = pending.identity.strip_prefix("approval:") else {
            return false;
        };
        let live = self.view.approvals.iter().any(|approval| {
            approval.request == request
                && approval.awaits_user()
                && (pending.arrival_seq == 0 || approval.seq == pending.arrival_seq)
        });
        live && self.land_decision(decision_queue::QueueId::Approval(request.to_owned()))
    }

    fn land_question(&mut self, pending: &PendingAttentionLanding) -> bool {
        self.sync_interview();
        let Some(event) = self.live_question().and_then(|form| {
            let expected = format!("question:{}:{}", form.question.id, form.event);
            let matches_seq = pending.arrival_seq == 0 || form.event == pending.arrival_seq;
            (matches_seq && pending.identity == expected).then_some(form.event)
        }) else {
            return false;
        };
        self.land_decision(decision_queue::QueueId::Question(event))
    }

    fn land_completion(&mut self, pending: &PendingAttentionLanding) -> bool {
        let Some(TranscriptCard::Completion { seq, .. }) = self.view.active_completion() else {
            return false;
        };
        let seq = *seq;
        (pending.arrival_seq == 0 || seq == pending.arrival_seq)
            && self.land_decision(decision_queue::QueueId::Completion(seq))
    }

    fn land_decision(&mut self, id: decision_queue::QueueId) -> bool {
        self.suspend_overlays_for_landing();
        if !self.select_decision(id) {
            return false;
        }
        self.prompt_focus = decision_queue::PromptFocus::Focused;
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        true
    }

    /// The row of the task an attention item names by its database id.
    fn attention_task(
        &self,
        pending: &PendingAttentionLanding,
        uuid: &str,
    ) -> Landing<&view::TaskRow> {
        self.view
            .tasks
            .iter()
            .find(|task| task.uuid.as_deref() == Some(uuid))
            .filter(|_| pending.plan.is_none() || pending.plan == self.view.plan)
            .ok_or_else(|| {
                let reason = pending.reason.as_deref().unwrap_or(&pending.status);
                format!(
                    "✗ This item still needs attention, but its task is not in the loaded plan: {}",
                    view::clean_line(reason)
                )
            })
    }

    fn land_task_stop(&mut self, pending: &PendingAttentionLanding) -> Landing {
        let uuid = pending.task.as_deref().unwrap_or_default();
        let task = self.attention_task(pending, uuid)?;
        // A restart cuts work off without a task event, and a legacy stop has
        // none either: there the revalidated record alone tells of the stop.
        let unannounced =
            pending.arrival_seq == 0 || pending.identity.starts_with("task-interrupted:");
        if !unannounced && !unblock::is_blocked(&task.status) {
            return Err(GONE.into());
        }
        let key = format!("worker:{}", task.id);
        self.open_landed_summary(key, pending.reason.as_deref());
        Ok(())
    }

    fn land_session_stop(&mut self, pending: &PendingAttentionLanding) -> bool {
        let role = pending.role.as_deref().unwrap_or(ORCHESTRATOR);
        let landed = self.open_named_session_stop(
            role,
            pending.plan.as_deref(),
            &pending.status,
            pending.reason.as_deref(),
        );
        if landed && self.prompt_focus == decision_queue::PromptFocus::Focused {
            self.prompt_focus = decision_queue::PromptFocus::Dismissed;
        }
        landed
    }

    fn land_agent_question(&mut self, pending: &PendingAttentionLanding) -> Landing {
        let key = match pending.task.as_deref() {
            Some(uuid) => {
                let task = self.attention_task(pending, uuid)?;
                if matches!(task.status.as_str(), "approved" | "cancelled" | "skipped") {
                    return Err(GONE.into());
                }
                let role = pending.role.as_deref().and_then(crate::lean::task_role);
                let agent = if role.is_some_and(|(_, reviewer)| reviewer) {
                    "reviewer"
                } else {
                    "worker"
                };
                format!("{agent}:{}", task.id)
            }
            None => pending
                .role
                .clone()
                .unwrap_or_else(|| "conversation".to_owned()),
        };
        self.open_landed_summary(key, None);
        if let Some(reason) = pending
            .reason
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        {
            self.notice = Some(reason.to_owned());
        }
        Ok(())
    }

    /// Opens an agent's current Summary from its top. A search kept on that
    /// tab may hide the stop's reason there, so the notice shows it too.
    pub(in crate::lean::tui) fn open_landed_summary(&mut self, key: String, reason: Option<&str>) {
        self.suspend_overlays_for_landing();
        if self.prompt_focus == decision_queue::PromptFocus::Focused {
            self.prompt_focus = decision_queue::PromptFocus::Dismissed;
        }
        if key != "conversation" {
            self.select_node(key.clone());
        }
        self.open_details(key);
        self.workbench_select_tab(WorkbenchTab::Summary);
        let Some(details) = self.details.as_mut() else {
            return;
        };
        details.scroll = 0;
        if let Some(reason) = reason.filter(|_| !details.query.is_empty()) {
            self.notice = Some(view::clean_line(reason));
        }
        if details.selected_round.is_some() {
            details.change_round(&self.view, details.available_rounds.len() as isize);
            details.selected_round = None;
            self.navigation
                .update_presentation(|presentation| presentation.round = None);
            self.fetch_task();
        }
    }
}

fn record_matches_pending(
    record: &attention::AttentionRecord,
    pending: &PendingAttentionLanding,
) -> bool {
    record.key == pending.key
        && record.owner == pending.owner
        && record.item.kind == pending.kind
        && record.item.identity == pending.identity
        && record.item.arrival_seq == pending.arrival_seq
        && record.item.plan == pending.plan
        && record.item.task == pending.task
        && record.item.role == pending.role
}

#[cfg(test)]
#[path = "attention_jump_tests.rs"]
mod tests;
