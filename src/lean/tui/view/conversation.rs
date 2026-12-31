use super::*;
mod progress;
use progress::{is_running, progress_line};

impl View {
    /// The completion the user can still act on: the newest completion card,
    /// unless the user has sent a message since it landed or its work has
    /// already been continued. Derived from retained history so reconnecting
    /// restores the same state.
    ///
    /// This is the one rule that decides which completion a choice belongs to:
    /// every surface that reads that card or moves its cursor goes through it,
    /// so a card the user has written to since can never be offered an action.
    pub(in crate::lean::tui) fn active_completion(&self) -> Option<&TranscriptCard> {
        let index = self.active_completion_index()?;
        self.cards.get(index)
    }

    pub(in crate::lean::tui) fn active_completion_seq(&self) -> Option<u64> {
        match self.active_completion()? {
            TranscriptCard::Completion { seq, .. } => Some(*seq),
            _ => None,
        }
    }

    /// The same completion card, ready to record a choice on it.
    pub(in crate::lean::tui) fn active_completion_mut(&mut self) -> Option<&mut TranscriptCard> {
        let index = self.active_completion_index()?;
        self.cards.get_mut(index)
    }

    /// Index of the card [`View::active_completion`] describes, or `None` when
    /// the user has sent a message since the session finished or its work has
    /// already been continued.
    fn active_completion_index(&self) -> Option<usize> {
        use crate::lean::daemon::{SessionActionKind, SessionActionResult};
        for (index, card) in self.cards.iter().enumerate().rev() {
            match card {
                TranscriptCard::Message(message)
                    if message.kind == "user"
                        && matches!(message.state.as_str(), "sent" | "delivered" | "answered")
                        && !self.nonblocking_action_messages.contains(&message.id) =>
                {
                    return None;
                }
                TranscriptCard::Completion { actions, .. } => {
                    let continued = actions.iter().any(|action| {
                        action.kind == SessionActionKind::ContinueWork
                            && match &action.result {
                                Some(SessionActionResult::Queued { message }) => *message > 0,
                                Some(SessionActionResult::Succeeded { .. }) => true,
                                _ => false,
                            }
                    });
                    return (!continued).then_some(index);
                }
                _ => {}
            }
        }
        None
    }

    /// Move the session completion card's cursor without asking the daemon for
    /// anything: a raised option is shown, not sent. Distinct from
    /// [`crate::lean::tui::App::select_session_action`], which is the confirm that
    /// does ask.
    pub(in crate::lean::tui) fn raise_completion_action(&mut self, index: usize) {
        if let Some(TranscriptCard::Completion {
            actions, selected, ..
        }) = self.active_completion_mut()
        {
            *selected = index.min(actions.len().saturating_sub(1));
        }
    }

    /// Arrival sequence of the completion card `target` names. That sequence
    /// is the one identity a completion action belongs to: a result recorded
    /// for an earlier completion must not appear on a later one.
    pub(in crate::lean::tui) fn completion_seq(&self, target: &CompletionTarget) -> Option<u64> {
        match self.completion_for(target) {
            Some(TranscriptCard::Completion { seq, .. }) => Some(*seq),
            _ => None,
        }
    }

    /// The completion card `target` names, for a reader that has to look at it
    /// before recording on it.
    pub(in crate::lean::tui) fn completion_for(
        &self,
        target: &CompletionTarget,
    ) -> Option<&TranscriptCard> {
        self.cards.get(self.completion_target_index(target)?)
    }

    /// Look up the completion independently of its displayed action results.
    pub(super) fn completion_target_index(&self, target: &CompletionTarget) -> Option<usize> {
        self.cards.iter().rposition(|card| match (card, target) {
            (TranscriptCard::Completion { seq, .. }, CompletionTarget::Sequence(wanted)) => {
                seq == wanted
            }
            (TranscriptCard::Completion { .. }, CompletionTarget::Latest) => true,
            _ => false,
        })
    }

    pub fn comment_state(&self, id: u64) -> &str {
        match self.comments.get(&id) {
            Some(comment) if comment.status != "open" => &comment.status,
            _ => self
                .comment_progress
                .get(&id)
                .map_or("queued", |progress| progress.state.as_str()),
        }
    }

    pub fn comment_error(&self, id: u64) -> Option<&str> {
        self.comment_progress.get(&id)?.error.as_deref()
    }

    /// Keep the comment identity visible even when tool activity changes.
    pub fn comment_activity(&self) -> Option<String> {
        let active: Vec<_> = self
            .comment_progress
            .iter()
            .filter(|(_, progress)| progress.state == "addressing")
            .filter_map(|(id, _)| self.comments.get(id))
            .collect();
        let first = active.first()?;
        let ids = active
            .iter()
            .map(|comment| format!("#{}", comment.id))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "Addressing comment {ids} (comment agent): {}",
            clean(&first.text)
        ))
    }

    pub fn orchestrator_activity(&self) -> Option<String> {
        self.comment_activity().or_else(|| self.activity.clone())
    }

    pub(super) fn push(&mut self, style: Style, text: impl Into<String>) {
        self.transcript.push(Entry {
            style,
            text: clean(&text.into()),
        });
    }

    pub fn plan_proposed(&self) -> bool {
        self.pending_scope_revision
            || (!self.tasks.is_empty()
                && self.tasks.iter().all(|task| {
                    task.status == "proposed"
                        || self
                            .task_meta
                            .get(&task.id)
                            .is_some_and(|meta| meta.retained)
                }))
    }

    /// Where the conversation is: the graph only makes sense once work runs.
    pub fn stage(&self) -> Stage {
        if let Some(stage) = self.workflow_stage() {
            return stage;
        }
        if self.plan_proposed() {
            return Stage::Review;
        }
        if self.tasks.iter().any(|task| is_running(&task.status)) {
            return Stage::Executing;
        }
        if !self.tasks.is_empty()
            && self
                .agents
                .iter()
                .any(|(key, agent)| agent.running && key == super::AUDITOR)
        {
            return Stage::Audit;
        }
        self.stage_after_activity()
    }

    fn workflow_stage(&self) -> Option<Stage> {
        match self.workflow_phase.as_deref() {
            Some("interview") => Some(Stage::Interview),
            Some("planning")
                if self.tasks.is_empty()
                    || self.tasks.iter().all(|task| task.status == "cancelled") =>
            {
                Some(Stage::Planning)
            }
            _ => None,
        }
    }

    fn stage_after_activity(&self) -> Stage {
        if self.activity.is_some() && !self.tasks.iter().all(|task| task.status == "approved") {
            return if self.tasks.is_empty() {
                Stage::Interview
            } else {
                Stage::Planning
            };
        }
        if self.tasks.is_empty() {
            return if self.has_started() {
                Stage::Interview
            } else {
                Stage::Fresh
            };
        }
        if self.audit_retryable() {
            Stage::Blocked
        } else if self.tasks.iter().all(|task| task.status == "approved") {
            Stage::Done
        } else {
            Stage::Blocked
        }
    }

    fn has_started(&self) -> bool {
        self.activity.is_some()
            || !self.transcript.is_empty()
            || !self.messages.is_empty()
            || !self.cards.is_empty()
    }

    /// Comments on the plan the user has written but not yet sent.
    pub fn draft_plan_comments(&self) -> Vec<&Comment> {
        self.open_plan_comments()
            .into_iter()
            .filter(|c| c.status == "draft")
            .collect()
    }

    /// Unresolved comments targeting the current plan document or whole plan.
    pub fn open_plan_comments(&self) -> Vec<&Comment> {
        let Some(plan_id) = self.plan.as_deref() else {
            return Vec::new();
        };
        let prefix = format!("plan:{plan_id}:");
        let exact = format!("plan:{plan_id}");
        self.comments
            .values()
            .filter(|c| c.status == "open" || c.status == "draft")
            .filter(|c| {
                (c.plan_id.is_none() || c.plan_id.as_deref() == Some(plan_id))
                    && (c.target == "plan"
                        || c.target == exact
                        || c.target.starts_with(&prefix)
                        || c.target.starts_with("plan:line:"))
            })
            .collect()
    }

    /// Whether the plan ended with tasks that can run again.
    pub fn plan_resumable(&self) -> bool {
        let settled_or_idle_queued =
            |status: &str| status::finished(status) || (self.idle && status == status::QUEUED);
        self.audit_retryable()
            || (self
                .tasks
                .iter()
                .all(|task| settled_or_idle_queued(&task.status))
                && self.tasks.iter().any(|task| {
                    matches!(
                        task.status.as_str(),
                        "cancelled"
                            | "failed"
                            | "coordinating"
                            | "needs_user"
                            | "skipped"
                            | "waiting"
                    ) || (self.idle && task.status == status::QUEUED)
                }))
    }

    pub fn audit_retryable(&self) -> bool {
        self.audit_error.is_some()
            && self.plan.is_some()
            && !self.pending_scope_revision
            && self
                .goal_agents()
                .has(&crate::lean::tasks::OptionalAgent::FinalAudit)
            && !self.tasks.is_empty()
            && self.tasks.iter().all(|task| task.status == "approved")
            && !self.agents.get(AUDITOR).is_some_and(|agent| agent.running)
    }

    /// The agent key of a session role (`worker:<uuid>` → `worker:t1`).
    pub(in crate::lean::tui) fn agent_key(&self, role: &str) -> String {
        if let Some(family) = planning_family(role) {
            return family.to_owned();
        }
        match role.split_once(':') {
            Some((who, uuid)) => match self.task_rows.get(uuid) {
                Some(&row) => format!("{who}:{}", self.tasks[row].id),
                None => role.to_owned(),
            },
            None => role.to_owned(),
        }
    }

    /// The agent key of a message's sender or recipient display name.
    pub(in crate::lean::tui) fn mail_key(name: &str) -> String {
        match name {
            ORCHESTRATOR | PLAN_REVIEWER | AUDITOR | "user" | "runtime" => name.to_owned(),
            crate::lean::PLANNER => crate::lean::PLANNER.to_owned(),
            crate::lean::COMMENT_ORCHESTRATOR => crate::lean::COMMENT_ORCHESTRATOR.to_owned(),
            name => match name.split_once('/') {
                Some((task, _)) => format!("reviewer:{task}"),
                None => format!("worker:{name}"),
            },
        }
    }

    /// Both inspectors show the last three exchanges, newest first.
    pub(in crate::lean::tui) fn recent_messages(&self, key: &str) -> Vec<&MessageEntry> {
        self.messages
            .iter()
            .rev()
            .filter(|message| self.message_involves(message, key))
            .take(3)
            .collect()
    }

    /// Match display names, plan-local role addresses and runtime task UUIDs.
    pub(in crate::lean::tui) fn message_involves(&self, message: &MessageEntry, key: &str) -> bool {
        [&message.sender, &message.target]
            .into_iter()
            .any(|endpoint| {
                self.agent_key(endpoint) == key || self.agent_key(&Self::mail_key(endpoint)) == key
            })
    }

    /// A short line for what just happened to a task, kept in one card.
    pub(super) fn report_progress(
        &mut self,
        id: &str,
        title: &str,
        was: (&str, u64),
        now: (&str, u64),
        reason: Option<String>,
    ) {
        let Some((line, tone)) = progress_line(self, id, title, was, now, reason) else {
            return;
        };
        self.append_progress_line(line, tone);
    }

    fn append_progress_line(&mut self, line: String, tone: crate::lean::tui::theme::Tone) {
        use crate::lean::tui::theme::Tone;
        if let Some(TranscriptCard::System {
            title,
            text,
            tone: card_tone,
            sent_at,
            ..
        }) = self.cards.last_mut()
            && title == "Progress"
        {
            *sent_at = self.event_created_ms.or(*sent_at);
            text.push('\n');
            text.push_str(&line);
            let skip = text.lines().count().saturating_sub(PROGRESS_LINES);
            *text = text.lines().skip(skip).collect::<Vec<_>>().join("\n");
            if tone != Tone::Done {
                *card_tone = tone;
            }
            return;
        }
        self.cards.push(TranscriptCard::System {
            sent_at: self.event_created_ms,
            title: "Progress".into(),
            meta: String::new(),
            text: line,
            tone,
        });
    }

    pub(super) fn system_card(
        &mut self,
        title: &str,
        text: String,
        tone: crate::lean::tui::theme::Tone,
    ) {
        self.cards.push(TranscriptCard::System {
            sent_at: self.event_created_ms,
            title: title.into(),
            meta: String::new(),
            text,
            tone,
        });
    }

    /// Moves the user's messages from one delivery state to the next.
    pub(super) fn advance_messages(&mut self, from: &str, to: &str) {
        self.set_message_state(to, |message| {
            message.kind == "user" && message.state == from
        });
    }

    /// The inspector and the transcript each keep a copy of visible messages.
    pub(super) fn set_message_state(
        &mut self,
        state: &str,
        matches: impl Fn(&MessageEntry) -> bool,
    ) {
        let cards = self.cards.iter_mut().filter_map(|card| match card {
            TranscriptCard::Message(message) => Some(message),
            _ => None,
        });
        for message in self.messages.iter_mut().chain(cards) {
            if matches(message) {
                state.clone_into(&mut message.state);
            }
        }
    }

    pub(super) fn row_of(&mut self, key: &str) -> Option<&mut TaskRow> {
        let id = key.split_once(':')?.1;
        self.tasks.iter_mut().find(|task| task.id == id)
    }
}
