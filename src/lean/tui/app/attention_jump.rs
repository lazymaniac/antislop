use super::super::input_owner::InputOwner;
use super::super::*;
use crate::lean::{AttentionItem, AttentionKind, task_role};

/// The outcome of landing; the error says why the jump was cancelled.
type Landing<T = ()> = std::result::Result<T, String>;

const GONE: &str = "Attention item is already resolved or no longer present.";
const SUPERSEDED: &str = "Attention item was superseded by a newer state; jump cancelled.";

/// A pending attention jump waiting for destination history replay to reach
/// the target's actual arrival sequence (or coherent replay completion for
/// legacy eventless records) before revalidating and landing.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean::tui) struct PendingAttentionLanding {
    pub record: attention::AttentionRecord,
    pub generation: u64,
    pub navigation_revision: u64,
    pub replay_observed: bool,
}

/// When the user is done with what an attention jump landed on.
pub(in crate::lean::tui) enum LandingEnd {
    /// The decision is dismissed or leaves the queue.
    Decision(decision_queue::QueueId),
    /// The recovery panel, with the note a choice may ask for, is closed.
    Recovery,
    /// The user leaves the Workbench.
    Workbench,
}

/// What the unfinished landing closed. It lives only while its conversation
/// stays open: leaving puts everything back first.
pub(in crate::lean::tui) struct LandingCover {
    conversation: ConversationKey,
    end: LandingEnd,
    pub(in crate::lean::tui) overlays: ConversationState,
    /// Settings belong to the project; only their visibility is covered.
    pub(in crate::lean::tui) settings: bool,
    /// Where the closed editor saves its text, whatever the plan is later.
    draft: Option<String>,
    /// The landing is over and the overlays wait for the keys to be free.
    ended: bool,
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

        let origin_key = self.active_conversation_key();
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
        switch_result?;

        // Input handlers compare this revision, so the jump is not taken for
        // a later navigation by the very key or click that started it.
        self.navigation_revision = self.navigation_revision.wrapping_add(1);
        self.pending_attention_landing = Some(PendingAttentionLanding {
            record,
            generation: self.generation,
            navigation_revision: self.navigation_revision,
            replay_observed: same_conversation_and_owner
                && self.view.after > 0
                && !self.history_replay_pending(),
        });

        self.try_complete_attention_landing();
        Ok(())
    }

    /// Drops what a jump kept about a deleted conversation.
    pub(in crate::lean::tui) fn forget_attention_jump(&mut self, deleted: &ConversationKey) {
        self.pending_attention_landing
            .take_if(|pending| pending.record.key.conversation == *deleted);
        if let Some(cover) = self
            .landing_cover
            .as_mut()
            .filter(|cover| cover.conversation == *deleted)
        {
            cover.overlays = ConversationState::default();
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
            && pending.record.key.conversation == *conversation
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
        if self.active_conversation_key() != pending.record.key.conversation
            || self.generation != pending.generation
            || self.navigation_revision != pending.navigation_revision
            || (!self.projects.is_empty()
                && self.project_index(&pending.record.owner) != Some(self.active_project))
        {
            self.pending_attention_landing = None;
            self.notice = Some("Pending attention jump cancelled after navigation.".into());
            return;
        }

        let current = self.attention.get(&pending.record.key);
        let stale = self
            .attention
            .stale(&pending.record.key.conversation)
            .is_some();
        match &current {
            None if !stale => {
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
        if pending.record.item.arrival_seq > 0 {
            if self.view.after < pending.record.item.arrival_seq {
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
        self.pending_attention_landing = None;
        if let Err(notice) = self.land_attention(&current.item) {
            self.cancel_attention_landing(notice);
        }
    }

    /// Ends a jump that found nothing to land on. It has closed nothing.
    fn cancel_attention_landing(&mut self, notice: String) {
        self.pending_attention_landing = None;
        self.notice = Some(notice);
    }

    /// Keeps the full reasons of the active conversation's stopped tasks and
    /// session roles with its view, whose events carry only a bounded line or,
    /// for work a restart cut off, none at all.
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

    /// Clears the way for a landing, keeping what it covers until `end`.
    pub(in crate::lean::tui) fn suspend_overlays_for_landing(&mut self, end: LandingEnd) {
        let conversation = self.active_conversation_key();
        let mut overlays = ConversationState::capture(self);
        if let (Some(diff), Some(owner)) = (&overlays.diff, overlays.diff_owner()) {
            self.diff_states
                .insert((conversation.clone(), owner.to_owned()), diff.clone());
        }
        let mut settings = self.config_opening
            || self
                .config_editor
                .as_ref()
                .is_some_and(|editor| editor.visible);
        let mut draft = overlays
            .editor
            .as_ref()
            .map(|editor| self.draft_key(editor));
        if let Some(earlier) = self
            .landing_cover
            .take()
            .filter(|cover| cover.conversation == conversation)
        {
            overlays.keep_earlier(earlier.overlays);
            settings |= earlier.settings;
            draft = draft.or(earlier.draft);
        }
        if let Some(editor) = self.editor.take().filter(|editor| !editor.input.is_empty()) {
            self.save_comment_editor(editor);
        }
        self.release_returned();
        self.confirm = None;
        self.agent_menu = None;
        self.help = None;
        self.picker = None;
        self.plan_history = None;
        if let Some(editor) = self.config_editor.as_mut() {
            editor.visible = false;
        }
        if let Some(review) = self.review.as_mut() {
            review.visible = false;
        }
        self.flow_editor = None;
        self.graph_filters = None;
        self.recovery_consent = None;
        self.unblock = None;
        self.plan_view = None;
        self.diff = None;
        self.landing_cover = Some(LandingCover {
            conversation,
            end,
            overlays,
            settings,
            draft,
            ended: false,
        });
    }

    /// A review screen the user has been moved on from must not come back with
    /// what a jump covered.
    pub(in crate::lean::tui) fn drop_covered_review(&mut self, conversation: &ConversationKey) {
        let cover = self.landing_cover.as_mut();
        if let Some(cover) = cover.filter(|cover| cover.conversation == *conversation) {
            cover.overlays.review = None;
        }
    }

    /// Once the user is done with what the landing showed, brings back what it
    /// closed as soon as nothing else takes the keys.
    pub(in crate::lean::tui) fn settle_attention_landing(&mut self) {
        self.end_closed_holds();
        if self.native_focused() {
            return;
        }
        let Some(cover) = &self.landing_cover else {
            return;
        };
        if !cover.ended && !self.landing_finished(&cover.end) {
            return;
        }
        self.end_landing_cover();
        if self.keys_are_free() && !self.covered_settings_loading() {
            let before = self.open_overlays();
            self.restore_covered();
            let mut returned = self.open_overlays();
            returned.retain(|owner| !before.contains(owner));
            self.hold_returned(returned);
        }
    }

    fn landing_finished(&self, end: &LandingEnd) -> bool {
        match end {
            LandingEnd::Decision(id) => {
                self.prompt_focus == decision_queue::PromptFocus::Dismissed
                    || !self
                        .decision_queue()
                        .iter()
                        .any(|decision| decision.id == *id)
            }
            LandingEnd::Recovery => {
                self.unblock.is_none()
                    && self.recovery_consent.is_none()
                    && !self
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.target.starts_with("unblock:"))
            }
            LandingEnd::Workbench => self.navigation.screen != Screen::Workbench,
        }
    }

    /// Keeps an ended landing ended: its Diff shows again, and what a newer
    /// overlay of the same kind replaces is dropped.
    fn end_landing_cover(&mut self) {
        let open = self.open_overlays();
        let Some(mut cover) = self.landing_cover.take() else {
            return;
        };
        cover.ended = true;
        if let Some(diff) = cover.overlays.diff.take() {
            let mut shown = ConversationState::capture(self);
            let owner = cover.overlays.diff_owner();
            if owner.is_some() && owner == shown.diff_owner() {
                self.diff = shown.diff.take().or(Some(diff));
            }
        }
        for owner in open {
            match owner {
                InputOwner::Config => cover.settings = false,
                InputOwner::Flow => cover.overlays.flow_editor = None,
                InputOwner::Filters => cover.overlays.graph_filters = None,
                InputOwner::Consent => cover.overlays.recovery_consent = None,
                InputOwner::Recovery => cover.overlays.unblock = None,
                InputOwner::Editor => cover.overlays.editor = None,
                InputOwner::Plan => cover.overlays.plan_view = None,
                InputOwner::Review => cover.overlays.review = None,
                _ => {}
            }
        }
        self.landing_cover = Some(cover);
    }

    /// Whether nothing else would take what is typed next: no overlay, form or
    /// native terminal, not the composer and no waiting decision.
    fn keys_are_free(&self) -> bool {
        let decision = self.selected_decision().is_some()
            && self.head_keys(false) != decision_queue::HeadKeys::NONE;
        !self.native_input_blocked() && !decision
    }

    fn covered_settings_loading(&self) -> bool {
        self.config_opening
            && self.config_editor.is_none()
            && self
                .landing_cover
                .as_ref()
                .is_some_and(|cover| cover.settings)
    }

    /// Puts everything back before the conversation is left. It is saved and
    /// shown again like any other, so nothing is held.
    pub(in crate::lean::tui) fn uncover_landing(&mut self) {
        self.restore_covered();
        self.release_returned();
    }

    /// Puts what the landing closed back, unless something newer took its
    /// place. Only overlays return; everything else stays as the user left it.
    fn restore_covered(&mut self) {
        let Some(cover) = self.landing_cover.take() else {
            return;
        };
        if cover.settings
            && let Some(editor) = self.config_editor.as_mut()
        {
            editor.visible = true;
        }
        if cover.conversation != self.active_conversation_key() {
            return;
        }
        let newer_editor = self.editor.is_some();
        let mut state = ConversationState::capture(self);
        state.resume_overlays(cover.overlays);
        state.restore_overlays(self);
        if !newer_editor {
            self.editor = state
                .editor
                .and_then(|editor| self.reopen_editor(editor, cover.draft.as_deref()));
        }
    }

    /// A closed editor left its text as a draft, which holds what happened to
    /// it since: reopen with the latest one, or not at all once its text is
    /// sent or removed. An empty editor never reopens over a newer draft.
    fn reopen_editor(&mut self, mut editor: Editor, closed: Option<&str>) -> Option<Editor> {
        let mut draft = self.restore_comment_draft(&editor.target);
        if draft.0.is_empty()
            && let Some(key) = closed
        {
            draft = self.take_comment_draft(key).unwrap_or_default();
        }
        let (input, anchor) = draft;
        if input.is_empty() {
            return editor.input.is_empty().then_some(editor);
        }
        editor.input = input;
        editor.diff_anchor = anchor.or(editor.diff_anchor);
        Some(editor)
    }

    fn land_attention(&mut self, item: &AttentionItem) -> Landing {
        let landed = match item.kind {
            AttentionKind::Approval => self.land_approval(item),
            AttentionKind::UserDecision
            | AttentionKind::InterviewQuestion
            | AttentionKind::ScopeConfirmation => self.land_question(item),
            AttentionKind::SessionCompletion => self.land_completion(item),
            AttentionKind::SessionStop => self.land_session_stop(item),
            AttentionKind::TaskStop => return self.land_task_stop(item),
            AttentionKind::AgentQuestion => return self.land_agent_question(item),
        };
        landed.then_some(()).ok_or_else(|| GONE.into())
    }

    fn land_approval(&mut self, item: &AttentionItem) -> bool {
        let Some(request) = item.identity.strip_prefix("approval:") else {
            return false;
        };
        let live = self.view.approvals.iter().any(|approval| {
            approval.request == request
                && approval.awaits_user()
                && (item.arrival_seq == 0 || approval.seq == item.arrival_seq)
        });
        live && self.land_decision(decision_queue::QueueId::Approval(request.to_owned()))
    }

    fn land_question(&mut self, item: &AttentionItem) -> bool {
        self.sync_interview();
        let Some(event) = self.live_question().and_then(|form| {
            let expected = format!("question:{}:{}", form.question.id, form.event);
            let matches_seq = item.arrival_seq == 0 || form.event == item.arrival_seq;
            (matches_seq && item.identity == expected).then_some(form.event)
        }) else {
            return false;
        };
        self.land_decision(decision_queue::QueueId::Question(event))
    }

    fn land_completion(&mut self, item: &AttentionItem) -> bool {
        let Some(seq) = self.view.active_completion_seq() else {
            return false;
        };
        (item.arrival_seq == 0 || seq == item.arrival_seq)
            && self.land_decision(decision_queue::QueueId::Completion(seq))
    }

    fn land_decision(&mut self, id: decision_queue::QueueId) -> bool {
        if !self.select_decision(id.clone()) {
            return false;
        }
        self.suspend_overlays_for_landing(LandingEnd::Decision(id));
        self.leave_text_fields();
        self.prompt_focus = decision_queue::PromptFocus::Focused;
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        true
    }

    /// An open text field ranks above a decision. Its text stays.
    fn leave_text_fields(&mut self) {
        if let Some(details) = self.details.as_mut() {
            details.editing = false;
            details.searching = false;
        }
        if self.navigation.focus == NavigationFocus::Composer {
            self.leave_composer();
        }
    }

    /// The row of the task an attention item names by its database id.
    fn attention_task(&self, item: &AttentionItem, uuid: &str) -> Landing<&view::TaskRow> {
        self.view
            .tasks
            .iter()
            .find(|task| task.uuid.as_deref() == Some(uuid))
            .filter(|_| item.plan.is_none() || item.plan == self.view.plan)
            .ok_or_else(|| {
                let reason = item.reason.as_deref().unwrap_or(&item.status);
                format!(
                    "✗ This item still needs attention, but its task is not in the loaded plan: {}",
                    view::clean_line(reason)
                )
            })
    }

    fn land_task_stop(&mut self, item: &AttentionItem) -> Landing {
        let uuid = item.task.as_deref().unwrap_or_default();
        let task = self.attention_task(item, uuid)?;
        // A restart cuts work off without a task event, and a legacy stop has
        // none either: there the revalidated record alone tells of the stop.
        let unannounced = item.arrival_seq == 0 || item.identity.starts_with("task-interrupted:");
        if !unannounced && !unblock::is_blocked(&task.status) {
            return Err(GONE.into());
        }
        let key = format!("worker:{}", task.id);
        self.open_landed_summary(key, item.reason.as_deref());
        Ok(())
    }

    fn land_session_stop(&mut self, item: &AttentionItem) -> bool {
        let role = item.role.as_deref().unwrap_or(ORCHESTRATOR);
        let landed = self.open_named_session_stop(
            role,
            item.plan.as_deref(),
            &item.status,
            item.reason.as_deref(),
        );
        if landed && self.prompt_focus == decision_queue::PromptFocus::Focused {
            self.prompt_focus = decision_queue::PromptFocus::Dismissed;
        }
        landed
    }

    fn land_agent_question(&mut self, item: &AttentionItem) -> Landing {
        let key = match item.task.as_deref() {
            Some(uuid) => {
                let task = self.attention_task(item, uuid)?;
                if matches!(task.status.as_str(), "approved" | "cancelled" | "skipped") {
                    return Err(GONE.into());
                }
                let role = item.role.as_deref().and_then(task_role);
                let agent = if role.is_some_and(|(_, reviewer)| reviewer) {
                    "reviewer"
                } else {
                    "worker"
                };
                format!("{agent}:{}", task.id)
            }
            None => item
                .role
                .clone()
                .unwrap_or_else(|| "conversation".to_owned()),
        };
        self.open_landed_summary(key, None);
        if let Some(reason) = item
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
        self.suspend_overlays_for_landing(LandingEnd::Workbench);
        if self.prompt_focus == decision_queue::PromptFocus::Focused {
            self.prompt_focus = decision_queue::PromptFocus::Dismissed;
        }
        self.graph_expanded = None;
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
    let (now, then) = (record, &pending.record);
    now.key == then.key
        && now.owner == then.owner
        && now.item.kind == then.item.kind
        && now.item.arrival_seq == then.item.arrival_seq
        && now.item.plan == then.item.plan
        && now.item.task == then.item.task
        && now.item.role == then.item.role
}

#[cfg(test)]
#[path = "attention_jump_tests.rs"]
mod tests;
