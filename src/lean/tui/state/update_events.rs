use super::super::*;
use serde_json::Value;

impl App {
    pub(super) fn apply_events(&mut self, update: Update) {
        let Update::Events {
            conversation,
            generation,
            events,
            idle,
            observer,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        self.apply_delivery_events(&conversation, &events);
        if conversation == self.active_conversation_key() && generation == self.generation {
            self.observer = observer;
            self.apply_active_event_batch(&events, idle);
            self.record_replay_catch_up();
            self.clear_history_wait_notice();
            self.sync_stop_reasons();
            self.mark_attention_replay_observed(&conversation, generation);
            self.try_complete_attention_landing();
            self.follow_ended_checks(&events);
            self.follow_code_review(&events);
        }
    }

    fn apply_delivery_events(&mut self, conversation: &ConversationKey, events: &[Value]) {
        for event in events {
            match event["kind"].as_str() {
                Some("mail_delivered") => self.apply_mail_delivered(conversation, event),
                Some("mail_delivery_failed") => {
                    self.apply_mail_delivery_failed(conversation, event)
                }
                _ => {}
            }
        }
    }

    fn apply_mail_delivered(&mut self, conversation: &ConversationKey, event: &Value) {
        for ((owner, _), composer) in self.agent_drafts.borrow_mut().iter_mut() {
            if owner != conversation || !delivery_matches(composer, event) {
                continue;
            }
            composer.delivery = Some(
                match event["payload"]["state"].as_str() {
                    Some("steered") => "steered into the running turn",
                    _ => "delivered",
                }
                .into(),
            );
            composer.error = None;
            composer.delivery_failure = None;
            composer.delivery_receipts.extend(
                event["payload"]["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64),
            );
        }
    }

    fn apply_mail_delivery_failed(&mut self, conversation: &ConversationKey, event: &Value) {
        for ((owner, _), composer) in self.agent_drafts.borrow_mut().iter_mut() {
            if owner != conversation || !failure_matches(composer, event) {
                continue;
            }
            composer.error = Some(format!(
                "Delivery failed; queued: {}",
                event["payload"]["reason"]
                    .as_str()
                    .unwrap_or("unknown error")
            ));
            save_delivery_failure(composer, event);
        }
    }

    fn apply_active_event_batch(&mut self, events: &[Value], idle: bool) {
        let previous_prompt = self.newest_prompt_arrival();
        let manual_plan = self.apply_view_events(events);
        let latest_prompt = self.newest_prompt_arrival();
        if latest_prompt > previous_prompt {
            self.prompt_focus = decision_queue::PromptFocus::Focused;
        } else if latest_prompt.is_none()
            && !self.explicit_selected_decision_live()
            && !self.offer_holds_keys()
        {
            self.prompt_focus = decision_queue::PromptFocus::Idle;
        }
        self.sync_interview();
        self.view.idle = idle;
        self.refetch_stale_details();
        let owner = self.workbench_terminal_owner();
        let newest_family_attempt =
            view::is_planning_family(&owner).then(|| self.newest_attempt_role(&owner));
        let owner_changed = |event: &&Value| {
            let role = event["payload"]["role"].as_str().unwrap_or_default();
            match &newest_family_attempt {
                Some(newest) => newest.as_deref() == Some(role),
                None => self.view.agent_key(role) == self.view.agent_key(&owner),
            }
        };
        let started = events
            .iter()
            .filter(owner_changed)
            .any(|event| event["kind"] == "turn_started");
        let finished = events
            .iter()
            .filter(owner_changed)
            .any(|event| event["kind"] == "turn_finished");
        if self.navigation.screen == Screen::Workbench && (started || finished) {
            if started {
                self.workbench_sessions_after = self.view.after;
                self.navigation
                    .update_presentation(|state| state.native_input = false);
                self.workbench_sessions.clear();
            }
            if let Some(details) = &mut self.details
                && started
            {
                details.sessions.clear();
            }
            if self.workbench_sessions_inflight.is_some() {
                self.workbench_sessions_pending = true;
            } else {
                self.fetch_workbench_sessions();
            }
        }
        self.open_pending_plan(manual_plan);
        self.sync_rigor_recommendation();
        self.autofocus_empty_session();
    }

    fn autofocus_empty_session(&mut self) {
        let Some(opened) = self.composer_autofocus_opened_at else {
            return;
        };
        let has_history = self.view.plan.is_some()
            || !self.view.tasks.is_empty()
            || self.view.cards.iter().any(|card| {
                matches!(
                    card,
                    TranscriptCard::Message(_)
                        | TranscriptCard::Plan { .. }
                        | TranscriptCard::Comment { .. }
                        | TranscriptCard::Completion { .. }
                )
            });
        if !has_history && self.history_replay_pending() {
            return;
        }
        self.composer_autofocus_opened_at = None;
        let waiting = self.view.interview_question.is_some()
            || self.view.approvals.iter().any(|a| a.awaits_user())
            || self.prompts_waiting() > 0;
        if !has_history && !waiting && opened == (self.generation, self.navigation_revision) {
            self.enter_composer();
        }
    }

    fn apply_view_events(&mut self, events: &[Value]) -> bool {
        use decision_queue::QueueId;

        let mut manual_plan = false;
        let conversation = self.active_conversation_key();
        let previous_completion = self.view.active_completion_seq();
        for event in events {
            manual_plan |=
                event["kind"] == "plan_proposed" && event["payload"]["automatic"] != true;
            if event["kind"] == "approval_resolved"
                && let Some(request) = event["payload"]["request"].as_str()
            {
                self.retire_decision(&conversation, QueueId::Approval(request.to_owned()));
            }
            if event["kind"] == "review_offer_answered" {
                self.retire_decision(&conversation, QueueId::Offer);
            }
            let previous_question = self.view.interview_question.as_ref().map(|(seq, _)| *seq);
            let shown_completion = self.view.active_completion_seq();
            let origin = self.action_message_origin(event);
            if let Some(settlement) = self.view.project_event(event, origin) {
                self.retire_session_action(&conversation, settlement);
            }
            if let Some(seq) = previous_question
                && self.view.interview_question.as_ref().map(|(seq, _)| *seq) != Some(seq)
            {
                self.retire_decision(&conversation, QueueId::Question(seq));
            }
            self.resolve_attention(event, previous_question, shown_completion);
        }
        self.restore_session_action_status();
        if let Some(seq) = previous_completion
            && self.view.active_completion_seq() != Some(seq)
        {
            self.retire_decision(&conversation, QueueId::Completion(seq));
        }
        manual_plan
    }

    /// Settles attention entries `event` ended without waiting for the poll.
    fn resolve_attention(
        &mut self,
        event: &Value,
        previous_question: Option<u64>,
        previous_completion: Option<u64>,
    ) {
        let Some(seq) = event["seq"].as_u64() else {
            return;
        };
        let question = self.view.interview_question.as_ref().map(|(seq, _)| *seq);
        let completion = self.view.active_completion_seq();
        let mut resolutions = attention::Resolution::from_event(
            event,
            (previous_question, question),
            (previous_completion, completion),
        )
        .peekable();
        if resolutions.peek().is_none() {
            return;
        }
        let daemon = attention::daemon_key(self.client.state_dir());
        for resolution in resolutions {
            self.attention
                .resolve(&daemon, &self.conversation, resolution, seq);
        }
    }

    fn open_pending_plan(&mut self, saw_manual_plan: bool) {
        if let (Some(plan_view), Some(plan)) = (&mut self.plan_view, &self.view.plan)
            && plan_view.plan_id != *plan
        {
            plan_view.plan_id = plan.clone();
        }
        if saw_manual_plan && self.view.plan_proposed() && !self.view.tasks.is_empty() {
            let plan = self.view.plan.clone().unwrap_or_else(|| "plan".into());
            self.notice = Some(format!("Plan {plan} is ready · p review"));
            if !self.native_input_blocked()
                && !self.native_focused()
                && self.navigation.screen == Screen::Graph
            {
                self.run_workflow(Command::Plan);
            }
        }
    }
}

fn delivery_matches(composer: &details::Composer, event: &Value) -> bool {
    let ids_match = event["payload"]["ids"].as_array().is_some_and(|ids| {
        ids.iter()
            .any(|id| id.as_u64() == composer.mail && composer.mail.is_some())
    });
    let address_match = composer.sending
        && composer.address.is_some()
        && composer.address.as_deref() == event["payload"]["recipient"].as_str();
    ids_match || address_match
}

fn failure_matches(composer: &details::Composer, event: &Value) -> bool {
    composer.address.as_deref() == event["payload"]["recipient"].as_str()
        && event["payload"]["ids"].as_array().is_none_or(|ids| {
            composer.mail.is_none()
                || composer.sending
                || ids.iter().any(|id| id.as_u64() == composer.mail)
        })
}

fn save_delivery_failure(composer: &mut details::Composer, event: &Value) {
    let Some(ids) = event["payload"]["ids"].as_array() else {
        return;
    };
    let error = composer.error.clone().expect("delivery error");
    composer.delivery_failure = Some((ids.iter().filter_map(Value::as_u64).collect(), error));
}
