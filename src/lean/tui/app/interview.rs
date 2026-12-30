use super::super::*;
use crate::lean::store::confirms_scope;

const HISTORY_WAIT: &str = "Wait for session history to catch up before answering a question.";

impl App {
    pub(in crate::lean::tui) fn question_history_wait(&self) -> Option<&'static str> {
        self.live_question()
            .filter(|form| {
                form.history_wait == Some(self.generation) && self.opening_replay_pending()
            })
            .map(|_| HISTORY_WAIT)
    }

    pub(in crate::lean::tui) fn clear_history_wait_notice(&mut self) {
        if !self.opening_replay_pending() {
            self.notice.take_if(|notice| notice == HISTORY_WAIT);
        }
    }

    pub(in crate::lean::tui) fn sync_interview(&mut self) {
        if let Some((event, question)) = &self.view.interview_question {
            let autofocus = self.should_autofocus_question(*event);
            let active = self.active_conversation_key();
            let form = self.interview_forms.entry(active).or_insert_with(|| {
                let mut form = interview::Form::new(*event, question.clone());
                form.visible = autofocus;
                form
            });
            if form.event != *event {
                *form = interview::Form::new(*event, question.clone());
                form.visible = autofocus;
            }
            form.sync_scope_summary(
                self.view.scope_confirmation_summary.as_deref(),
                self.view.after,
            );
        }
        self.mark_resolved_question();
    }

    fn mark_resolved_question(&mut self) {
        if self.view.after == 0 || self.history_replay_pending() {
            return;
        }
        let asked = self
            .view
            .interview_question
            .as_ref()
            .map(|(event, _)| *event);
        if let Some(form) = self
            .interview_forms
            .get_mut(&self.active_conversation_key())
        {
            form.resolved = asked != Some(form.event);
        }
    }

    fn should_autofocus_question(&self, event: u64) -> bool {
        if self.plan_view.is_some()
            || self.review_visible()
            || self.native_focused()
            || !(self.view.workflow_phase.as_deref() == Some("interview")
                || self.view.user_decision)
            || !matches!(
                self.input_owner(input_owner::InputKind::Key),
                input_owner::InputOwner::Navigation | input_owner::InputOwner::Interview
            )
        {
            return false;
        }
        self.question_at_head(event)
    }

    pub(super) fn question_at_head(&self, event: u64) -> bool {
        if let Some(selected) = self.selected_decision() {
            return selected.id == decision_queue::QueueId::Question(event);
        }
        let earlier_approval = self
            .view
            .approvals
            .iter()
            .any(|approval| approval.awaits_user() && approval.seq <= event);
        let earlier_completion = self
            .view
            .active_completion_seq()
            .is_some_and(|seq| seq < event);
        !earlier_approval && !earlier_completion
    }

    pub(in crate::lean::tui) fn release_question(&mut self) {
        if let Some(form) = self
            .interview_forms
            .get_mut(&self.active_conversation_key())
        {
            form.summoned = false;
        }
    }

    pub(in crate::lean::tui) fn interview_visible(&self) -> bool {
        self.plan_view.is_none()
            && !self.review_visible()
            && self.live_question().is_some_and(|form| {
                (form.summoned || !self.text_field_active())
                    && self.question_at_head(form.event)
                    && (self.prompt_focus == decision_queue::PromptFocus::Focused
                        || form.visible
                            && (self.view.workflow_phase.as_deref() == Some("interview")
                                || self.view.user_decision))
            })
    }

    /// Sends an answer, or first has the agents of the scope it confirms chosen.
    pub(in crate::lean::tui) fn send_interview_answer(&mut self, text: String) {
        if !self.opening_replay_pending() && self.scope_awaits(&text) {
            self.open_scope_agents(text);
        } else {
            self.submit_interview_answer(text);
        }
    }

    /// Whether `answer` confirms the scope that waits for one now.
    pub(super) fn scope_awaits(&self, answer: &str) -> bool {
        let waiting = self.live_question().filter(|form| !form.sending);
        waiting.is_some_and(|form| confirms_scope(answer, &form.question.id))
    }

    pub(super) fn submit_interview_answer(&mut self, text: String) {
        if self.opening_replay_pending() {
            self.notice = Some(HISTORY_WAIT.into());
            let conversation = self.active_conversation_key();
            if let Some(form) = self.interview_forms.get_mut(&conversation) {
                form.wait_for_history(self.generation);
            }
            return;
        }
        let Some(live_event) = self.live_question().map(|form| form.event) else {
            self.notice = Some("That question is no longer waiting for an answer.".into());
            return;
        };
        let conversation = self.active_conversation_key();
        let Some(form) = self.interview_forms.get_mut(&conversation) else {
            return;
        };
        if form.event != live_event || form.sending || form.sent {
            return;
        }
        form.sending = true;
        form.error = None;
        let question = form.event;
        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let result = client
                .call(&Request::Conversation(
                    crate::lean::daemon::ConversationRequest::Send {
                        conversation: conversation.conversation.clone(),
                        operation_id: Some(crate::id()),
                        text,
                        to: None,
                        images: vec![],
                    },
                ))
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = updates.send(Update::InterviewResult {
                conversation,
                question,
                result,
            });
        });
    }
}
