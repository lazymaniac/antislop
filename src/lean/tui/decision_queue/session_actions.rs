//! Completion action submission and acknowledgement across event replay.

use crate::lean::daemon::{SessionActionKind, SessionActionResult};
use crate::lean::tui::{App, ConversationKey, Update, decision_queue::QueueId, view};
use serde_json::Value;

/// A completion action's local state, retained while history is replayed.
pub(in crate::lean::tui) struct SessionActionSubmission {
    pub(in crate::lean::tui) action: SessionActionKind,
    pub(in crate::lean::tui) operation_id: String,
    /// Reapply the attempt only after projecting the history it was made on.
    after: u64,
    pub(in crate::lean::tui) result: Option<SessionActionResult>,
    /// The request may have been accepted even though its reply was lost.
    pub(in crate::lean::tui) delivery_uncertain: bool,
    /// The user has armed this failed attempt for explicit confirmation.
    pub(in crate::lean::tui) retry_armed: bool,
    /// Same-action messages projected on this card while the reply is pending.
    pub(in crate::lean::tui) observed_requests: Vec<view::SessionActionSettlement>,
}

impl SessionActionSubmission {
    fn awaiting_receipt(&self) -> bool {
        self.result.is_none() || self.delivery_uncertain
    }
}

#[derive(Debug, PartialEq)]
pub(in crate::lean::tui) struct SessionActionReceipt {
    completion: u64,
    operation_id: String,
}

impl App {
    pub(super) fn completion_submissions(&self, id: &QueueId) -> &[SessionActionSubmission] {
        let QueueId::Completion(completion) = id else {
            return &[];
        };
        self.session_action_submissions
            .get(&self.active_conversation_key())
            .and_then(|cards| cards.get(completion))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn arm_completion_retry(&mut self, id: &QueueId, action: SessionActionKind) {
        let active = self.active_conversation_key();
        if let QueueId::Completion(completion) = id
            && let Some(submission) = self
                .session_action_submissions
                .get_mut(&active)
                .and_then(|cards| cards.get_mut(completion))
                .and_then(|items| items.iter_mut().find(|item| item.action == action))
        {
            submission.retry_armed = true;
        }
    }

    pub(in crate::lean::tui) fn completion_retry(
        &self,
        id: &QueueId,
        option: usize,
    ) -> Option<&SessionActionSubmission> {
        let submissions = self.completion_submissions(id);
        if submissions.is_empty() {
            return None;
        }
        let view::TranscriptCard::Completion { seq, actions, .. } =
            self.view.active_completion()?
        else {
            return None;
        };
        if *id != QueueId::Completion(*seq) {
            return None;
        }
        let action = actions.get(option)?;
        let Some(result @ SessionActionResult::Failed { .. }) = &action.result else {
            return None;
        };
        submissions.iter().find(|item| {
            item.action == action.kind
                && item.result.as_ref() == Some(result)
                && !item.delivery_uncertain
        })
    }

    pub(in crate::lean::tui) fn session_action_shortcut(&mut self, index: usize) -> bool {
        if let Some(view::TranscriptCard::Completion { seq, .. }) = self.view.active_completion() {
            let id = QueueId::Completion(*seq);
            if self.completion_retry(&id, index).is_some() {
                self.raise_head_option(&id, index);
                return true;
            }
        }
        self.select_session_action(index)
    }

    pub(in crate::lean::tui) fn completion_delivery_failures(
        &self,
        id: &QueueId,
    ) -> impl Iterator<Item = (&SessionActionSubmission, &str)> {
        self.completion_submissions(id)
            .iter()
            .filter_map(|item| match &item.result {
                Some(SessionActionResult::Failed { details }) => Some((item, details.as_str())),
                _ => None,
            })
    }

    pub(in crate::lean::tui) fn select_session_action(&mut self, index: usize) -> bool {
        let Some(view::TranscriptCard::Completion { seq, actions, .. }) =
            self.view.active_completion()
        else {
            return false;
        };
        let Some(action) = actions.get(index).map(|entry| entry.kind) else {
            return false;
        };
        let completion = *seq;
        if self.history_replay_pending() || completion < self.view.completion_history_after {
            self.notice =
                Some("Wait for session history to catch up before choosing an action.".into());
            return true;
        }
        if self
            .completion_retry(&QueueId::Completion(completion), index)
            .is_some_and(|retry| !retry.retry_armed)
        {
            return true;
        }
        let queued_in_view = actions
            .iter()
            .any(|entry| matches!(entry.result, Some(SessionActionResult::Queued { .. })));
        let conversation = self.active_conversation_key();
        let submissions = self
            .session_action_submissions
            .entry(conversation.clone())
            .or_default()
            .entry(completion)
            .or_default();
        // An empty history page cannot tell us whether the daemon committed
        // the request before the acknowledgement was lost.
        if submissions.iter().any(|item| item.delivery_uncertain) {
            self.notice = Some(format!(
                "{} {}",
                view::COMPLETION_DELIVERY_WAIT,
                view::COMPLETION_RETRY_RISK
            ));
            return true;
        }
        if queued_in_view
            || submissions.iter().any(|item| {
                item.result
                    .as_ref()
                    .is_none_or(|result| matches!(result, SessionActionResult::Queued { .. }))
            })
        {
            self.notice = Some(
                "A session action is already queued; wait for its result before choosing another."
                    .into(),
            );
            return true;
        }

        let operation_id = crate::id();
        submissions.retain(|item| item.action != action);
        submissions.push(SessionActionSubmission {
            action,
            operation_id: operation_id.clone(),
            after: self.view.after,
            result: None,
            delivery_uncertain: false,
            retry_armed: false,
            observed_requests: Vec::new(),
        });
        self.view.set_local_session_action_result(
            completion,
            action,
            SessionActionResult::Queued { message: 0 },
            self.view.after,
            false,
        );

        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let (result, delivery_uncertain) =
                client.submit_session_action(conversation.conversation.clone(), action);
            let _ = updates.send(Update::SessionAction {
                conversation,
                completion,
                operation_id,
                action,
                result,
                delivery_uncertain,
            });
        });
        true
    }

    /// Apply a reply to the completion and attempt that dispatched it. The
    /// card may be absent from the view while its conversation is replaying.
    pub(in crate::lean::tui) fn apply_session_action_result(&mut self, update: Update) {
        let Update::SessionAction {
            conversation,
            completion,
            operation_id,
            action,
            result,
            delivery_uncertain,
        } = update
        else {
            unreachable!()
        };
        let Some(submission) = self
            .session_action_submissions
            .get_mut(&conversation)
            .and_then(|completions| completions.get_mut(&completion))
            .and_then(|items| {
                items.iter_mut().find(|item| {
                    item.action == action
                        && item.operation_id == operation_id
                        && item.result.is_none()
                })
            })
        else {
            return;
        };
        submission.result = Some(result.clone());
        submission.delivery_uncertain = delivery_uncertain;
        let after = submission.after;
        let observed = match result {
            SessionActionResult::Queued { message } => submission
                .observed_requests
                .iter()
                .find(|request| request.message == message),
            // Same-text history can be from another client. A lost reply
            // supplies no message ID and does not resolve that ambiguity.
            _ if delivery_uncertain => None,
            _ => submission.observed_requests.last(),
        }
        .copied();
        if !delivery_uncertain {
            submission.observed_requests.clear();
        }
        if let SessionActionResult::Queued { message } = result
            && message > 0
        {
            self.session_action_acknowledgements
                .entry(conversation.clone())
                .or_default()
                .insert(
                    message,
                    SessionActionReceipt {
                        completion,
                        operation_id,
                    },
                );
        }
        if let Some(settlement) = observed {
            self.retire_session_action(&conversation, settlement);
        }
        if conversation == self.active_conversation_key() {
            if observed.is_none() && after <= self.view.after {
                self.view.set_local_session_action_result(
                    completion,
                    action,
                    result,
                    after,
                    delivery_uncertain,
                );
            }
            self.resolve_deferred_action_messages();
        }
    }

    pub(in crate::lean::tui) fn action_message_origin(
        &self,
        event: &Value,
    ) -> view::ActionMessageOrigin {
        use view::ActionMessageOrigin;
        if event["kind"] != "message" {
            return ActionMessageOrigin::Latest;
        }
        let Some((action, message)) = view::session_action_message(&event["payload"]) else {
            return ActionMessageOrigin::Latest;
        };
        let latest = self.view.completion_seq(&view::CompletionTarget::Latest);
        let at = event["seq"].as_u64().unwrap_or(self.view.after);
        self.session_action_message_origin(action, message, at, latest)
    }

    fn session_action_message_origin(
        &self,
        action: SessionActionKind,
        message: u64,
        at: u64,
        latest: Option<u64>,
    ) -> view::ActionMessageOrigin {
        use view::ActionMessageOrigin;

        let active = self.active_conversation_key();
        if let Some(receipt) = self
            .session_action_acknowledgements
            .get(&active)
            .and_then(|receipts| receipts.get(&message))
        {
            return ActionMessageOrigin::Completion(receipt.completion);
        }
        // A same-text message might come from an earlier submission or
        // another client. Poll boundaries and refusals supply no message ID.
        let earlier_attempt_could_match = self
            .session_action_submissions
            .get(&active)
            .into_iter()
            .flatten()
            .filter(|&(&completion, _)| Some(completion) != latest)
            .flat_map(|(_, submissions)| submissions)
            .any(|item| item.action == action && item.after < at && item.awaiting_receipt());
        if earlier_attempt_could_match {
            ActionMessageOrigin::Unconfirmed
        } else {
            ActionMessageOrigin::Latest
        }
    }

    fn resolve_deferred_action_messages(&mut self) {
        use view::ActionMessageOrigin;

        let mut deferred: Vec<_> = self.view.deferred_action_messages().collect();
        let conversation = self.active_conversation_key();
        deferred.sort_unstable_by_key(|(message, _, _, _)| *message);
        for (message, action, at, latest) in deferred {
            let completion = match self.session_action_message_origin(action, message, at, latest) {
                ActionMessageOrigin::Completion(completion) => Some(completion),
                ActionMessageOrigin::Latest => latest,
                ActionMessageOrigin::Unconfirmed => None,
            };
            if let Some(completion) = completion
                && let Some(settlement) = self
                    .view
                    .resolve_action_message(completion, action, message)
            {
                self.retire_session_action(&conversation, settlement);
            }
        }
    }

    /// Restore local results once replay reaches the history seen at dispatch.
    pub(in crate::lean::tui) fn restore_session_action_status(&mut self) {
        let active = self.active_conversation_key();
        let Some(completions) = self.session_action_submissions.get(&active) else {
            return;
        };
        for (completion, submissions) in completions {
            for item in submissions {
                if item.after <= self.view.after {
                    self.view.set_local_session_action_result(
                        *completion,
                        item.action,
                        item.result
                            .clone()
                            .unwrap_or(SessionActionResult::Queued { message: 0 }),
                        item.after,
                        item.delivery_uncertain,
                    );
                }
            }
        }
    }

    /// Retire the acknowledged attempt when its persisted request arrives.
    /// While a reply is pending, remember same-card observations so an exact
    /// acknowledgement can distinguish independent requests with the same text.
    pub(in crate::lean::tui) fn retire_session_action(
        &mut self,
        conversation: &ConversationKey,
        settlement: view::SessionActionSettlement,
    ) {
        use std::collections::hash_map::Entry;

        let view::SessionActionSettlement {
            completion,
            action,
            requested_at,
            message,
        } = settlement;
        let receipt = self
            .session_action_acknowledgements
            .get(conversation)
            .and_then(|receipts| receipts.get(&message));
        let Some(completions) = self.session_action_submissions.get_mut(conversation) else {
            return;
        };
        if let Entry::Occupied(mut entry) = completions.entry(completion) {
            entry.get_mut().retain_mut(|item| {
                let matches_request = receipt.map_or_else(
                    || {
                        item.after < requested_at
                            && !matches!(
                                &item.result,
                                Some(SessionActionResult::Queued { message: acknowledged })
                                    if *acknowledged != message
                            )
                    },
                    |receipt| item.operation_id == receipt.operation_id,
                );
                if item.action != action || !matches_request {
                    return true;
                }
                if receipt.is_none() && item.awaiting_receipt() {
                    if !item
                        .observed_requests
                        .iter()
                        .any(|request| request.message == message)
                    {
                        item.observed_requests.push(settlement);
                    }
                    return true;
                }
                false
            });
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        if completions.is_empty() {
            self.session_action_submissions.remove(conversation);
        }
    }
}
