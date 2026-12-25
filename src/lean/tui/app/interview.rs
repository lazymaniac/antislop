use super::super::*;

impl App {
    pub(in crate::lean::tui) fn sync_interview(&mut self) {
        if let Some((event, question)) = &self.view.interview_question {
            let autofocus = self.should_autofocus_question(*event);
            let form = self
                .interview_forms
                .entry(self.conversation.clone())
                .or_insert_with(|| {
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
        if let Some(form) = self.interview_forms.get_mut(&self.conversation) {
            form.resolved = asked != Some(form.event);
        }
    }

    fn should_autofocus_question(&self, event: u64) -> bool {
        if self.plan_view.is_some()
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
        let earlier_approval = self
            .view
            .approvals
            .iter()
            .any(|approval| approval.awaits_user() && approval.seq <= event);
        let earlier_completion = self.view.active_completion().is_some_and(
            |card| matches!(card, view::TranscriptCard::Completion { seq, .. } if *seq < event),
        );
        !earlier_approval && !earlier_completion
    }

    pub(in crate::lean::tui) fn release_question(&mut self) {
        if let Some(form) = self.interview_forms.get_mut(&self.conversation) {
            form.summoned = false;
        }
    }

    pub(in crate::lean::tui) fn interview_visible(&self) -> bool {
        self.plan_view.is_none()
            && self.live_question().is_some_and(|form| {
                (form.summoned || !self.text_field_active())
                    && self.question_at_head(form.event)
                    && (self.prompt_focus == decision_queue::PromptFocus::Focused
                        || form.visible
                            && (self.view.workflow_phase.as_deref() == Some("interview")
                                || self.view.user_decision))
            })
    }

    pub(in crate::lean::tui) fn send_interview_answer(&mut self, text: String) {
        let Some(form) = self.interview_forms.get_mut(&self.conversation) else {
            return;
        };
        if form.sending || form.sent {
            return;
        }
        form.sending = true;
        form.error = None;
        let question = form.event;
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.conversation.clone();
        std::thread::spawn(move || {
            let result = client
                .call(&Request::Conversation(
                    crate::lean::daemon::ConversationRequest::Send {
                        conversation: conversation.clone(),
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
