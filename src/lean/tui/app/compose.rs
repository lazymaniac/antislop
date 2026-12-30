use super::super::*;
use super::confirm::{ConfirmAction, Outgoing};
use crate::lean::RecoveryAction;
mod reopening;
mod send;
use reopening::reopened;
use send::{AgentMessageSend, AgentMessageTarget, CommentSend, comment_text, is_rejection_target};

impl App {
    pub fn submit(&mut self) {
        // They open a screen and send nothing; attached images stay.
        let opens = match self.input.text.trim() {
            "/review" | "/code-review" => Some(Command::CodeReview),
            "/security-review" => Some(Command::SecurityReview),
            _ => None,
        };
        if let Some(command) = opens {
            self.input.text.clear();
            self.reset_input_cursor();
            return self.run_workflow(command);
        }
        if self.reject_duplicate_send()
            || (self.input.text.trim().is_empty() && !self.has_pending_images())
        {
            return;
        }
        if self.navigation.session_delivery != crate::lean::store::Delivery::Queue
            && self.has_pending_images()
        {
            self.notice = Some("Images use queue delivery. Choose queue with Ctrl+T; draft and attachments retained.".into());
            return;
        }
        let recipient = send::address(&self.input.text).0.to_owned();
        if !self.asks_to_reopen(&recipient, Outgoing::Chat) {
            self.begin_chat_send();
        }
    }

    /// Whether the user has to agree first, since the message sets finished
    /// work back. The draft stays as it is.
    fn asks_to_reopen(&mut self, recipient: &str, message: Outgoing) -> bool {
        let finished = reopened(&self.view, recipient);
        if finished > 0 {
            self.ask_confirmation(ConfirmAction::Reopen { finished, message });
        }
        finished > 0
    }

    pub(super) fn send_agreed(&mut self, message: Outgoing) {
        match message {
            Outgoing::Chat => self.begin_chat_send(),
            Outgoing::Agent => self.send_agent_message(),
        }
    }

    pub(in crate::lean::tui) fn has_pending_images(&self) -> bool {
        self.image_drafts
            .get(&self.active_conversation_key())
            .is_some_and(|images| !images.is_empty())
    }

    fn reject_duplicate_send(&mut self) -> bool {
        if !self.sending {
            return false;
        }
        self.notice = Some("Sending in progress; draft preserved.".into());
        true
    }

    fn reset_input_cursor(&mut self) {
        self.input.cursor = 0;
        self.input.preferred_col = None;
        self.input_shown = 0;
    }

    fn begin_chat_send(&mut self) {
        let active = self.active_conversation_key();
        self.send_request_id += 1;
        let request_id = self.send_request_id;
        self.send_navigation.insert(
            (active.clone(), request_id),
            (self.generation, self.navigation_revision),
        );
        let text = self.input.text.clone();
        self.record_history(&text);
        let sent_text = std::mem::take(&mut self.input.text);
        let images = self.image_drafts.get(&active).cloned().unwrap_or_default();
        self.reset_input_cursor();
        self.scroll = 0;
        self.sending = true;
        self.pending_send = Some(sent_text.clone());
        self.failed_send = None;
        let operation_key = if images.is_empty() {
            sent_text.clone()
        } else {
            format!(
                "{sent_text}\0{}",
                images
                    .iter()
                    .map(|path| path.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\0")
            )
        };
        let operation_id = self
            .send_operations
            .entry((active.clone(), operation_key.clone()))
            .or_insert_with(crate::id)
            .clone();
        self.send_operation_keys
            .insert((active.clone(), request_id), operation_key);
        self.send_images
            .insert((active, request_id), images.clone());
        self.launch_chat_send(request_id, sent_text, operation_id, images);
    }

    fn launch_chat_send(
        &self,
        request_id: u64,
        sent_text: String,
        operation_id: String,
        images: Vec<std::path::PathBuf>,
    ) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.active_conversation_key();
        let generation = self.generation;
        let delivery = self.navigation.session_delivery;
        let directed = send::addressed_deliveries(
            &self.view,
            &conversation.conversation,
            &operation_id,
            &sent_text,
            delivery,
        );
        std::thread::spawn(move || {
            let result = if delivery != crate::lean::store::Delivery::Queue {
                directed
                    .and_then(|messages| send::send_addressed_deliveries(&client, messages))
                    .map(|_| ())
            } else {
                client
                    .call(&Request::Conversation(
                        crate::lean::daemon::ConversationRequest::Send {
                            conversation: conversation.conversation.clone(),
                            operation_id: Some(operation_id),
                            text: sent_text.clone(),
                            to: None,
                            images: images
                                .iter()
                                .map(|path| path.to_string_lossy().into_owned())
                                .collect(),
                        },
                    ))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            };
            let _ = updates.send(Update::SendResult {
                conversation,
                generation,
                request_id,
                sent_text,
                result,
            });
        });
    }

    pub(in crate::lean::tui) fn submit_agent_message(&mut self) {
        let Some(target) = self.agent_message_target() else {
            match self.details.as_ref().map(|details| details.key.clone()) {
                Some(key) if view::planning_specialist(&key).is_some() => {
                    self.notify_unaddressable(&key)
                }
                _ => self.report_unloaded_task(),
            }
            return;
        };
        let recipient = target.recipient.clone();
        if self.agent_message_waits(target) && !self.asks_to_reopen(&recipient, Outgoing::Agent) {
            self.send_agent_message();
        }
    }

    fn agent_message_waits(&self, target: AgentMessageTarget) -> bool {
        let drafts = self.agent_drafts.borrow();
        let written = drafts.get(&(target.conversation, target.recipient));
        written.is_some_and(|draft| !draft.sending && !draft.input.text.trim().is_empty())
    }

    fn send_agent_message(&mut self) {
        let target = self.agent_message_target();
        if let Some(send) = target.and_then(|target| self.prepare_agent_message(target)) {
            send.spawn();
        }
    }

    fn report_unloaded_task(&mut self) {
        let Some(details) = self
            .details
            .as_ref()
            .filter(|details| details.selected_round.is_none())
        else {
            return;
        };
        let written = details
            .drafts
            .borrow()
            .get(&details.composer_key())
            .is_some_and(|composer| !composer.input.text.trim().is_empty());
        if !written {
            return;
        }
        let reason = details
            .fetch_error
            .as_deref()
            .unwrap_or("the task is still loading");
        self.notice = Some(format!("✗ {reason}; the message is kept"));
    }

    fn agent_message_target(&self) -> Option<AgentMessageTarget> {
        let details = self.details.as_ref()?;
        let specialist = view::planning_specialist(&details.key).is_some();
        if details.selected_round.is_some() && !specialist {
            return None;
        }
        let (conversation, recipient) = details.composer_key();
        let task = details.task.as_ref();
        let addressed = if specialist {
            self.runtime_role(&details.key)?
        } else if let Some((role, _)) = recipient.split_once(':') {
            let uuid = task.and_then(|task| task["id"].as_str())?;
            format!("{role}:{uuid}")
        } else {
            recipient.clone()
        };
        let expected_run = if specialist {
            self.specialist_turn(&addressed)
        } else {
            task.and_then(|task| task["_latest_run"].as_str())
                .map(str::to_owned)
        };
        Some(AgentMessageTarget {
            conversation,
            recipient,
            addressed,
            plan: self.view.plan.clone(),
            expected_run,
            expected_round: task
                .filter(|_| !specialist)
                .and_then(|task| task["round"].as_u64())
                .map(|round| round as u32),
            delivery: details
                .drafts
                .borrow()
                .get(&(details.composer_key()))
                .map(|composer| composer.mode)
                .unwrap_or_default(),
        })
    }

    fn prepare_agent_message(&mut self, target: AgentMessageTarget) -> Option<AgentMessageSend> {
        let broadcast = if target.recipient == "all"
            && target.delivery != crate::lean::store::Delivery::Queue
        {
            let drafts = self.agent_drafts.borrow();
            let text = drafts
                .get(&(target.conversation.clone(), target.recipient.clone()))
                .map(|composer| composer.input.text.clone())
                .unwrap_or_default();
            drop(drafts);
            match send::addressed_deliveries(
                &self.view,
                &target.conversation.conversation,
                "broadcast",
                &format!("@all {text}"),
                target.delivery,
            ) {
                Ok(messages) => Some(messages),
                Err(error) => {
                    self.agent_drafts
                        .borrow_mut()
                        .entry((target.conversation.clone(), target.recipient.clone()))
                        .or_default()
                        .error = Some(error);
                    return None;
                }
            }
        } else {
            None
        };
        let mut drafts = self.agent_drafts.borrow_mut();
        let composer = drafts
            .entry((target.conversation.clone(), target.recipient.clone()))
            .or_default();
        if composer.sending || composer.input.text.trim().is_empty() {
            return None;
        }
        let text = composer.input.text.clone();
        if composer.sent_text.as_ref() != Some(&text)
            || composer
                .address
                .as_ref()
                .is_some_and(|address| *address != target.addressed)
        {
            composer.operation = None;
        }
        composer.sent_text = Some(text.clone());
        let operation = composer
            .operation
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        composer.sending = true;
        composer.delivery_receipts.clear();
        composer.error = None;
        composer.address = Some(target.addressed.clone());
        let broadcast = broadcast.map(|messages| {
            messages
                .into_iter()
                .map(|mut message| {
                    message.operation_id = format!("{}:{}", operation, message.recipient);
                    message
                })
                .collect()
        });
        Some(AgentMessageSend {
            broadcast,
            client: self.client.clone(),
            updates: self.updates.clone(),
            target,
            operation,
            text,
        })
    }

    pub fn submit_comment(&mut self) {
        if self.reject_duplicate_comment() {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let rejecting = is_rejection_target(&editor.target);
        if editor.input.text.trim().is_empty() && !rejecting {
            return;
        }
        self.begin_comment_send(rejecting);
    }

    fn reject_duplicate_comment(&mut self) -> bool {
        if !self.sending_comment {
            return false;
        }
        self.notice = Some("Sending comment in progress; draft preserved.".into());
        true
    }

    fn begin_comment_send(&mut self, rejecting: bool) {
        self.comment_request_id += 1;
        let request_id = self.comment_request_id;
        let editor = self.editor.take().expect("editing");
        if rejecting {
            self.plan_view = None;
        }
        self.sending_comment = true;
        self.pending_comment = Some(editor.clone());
        self.failed_comment = None;
        let operation_id = self.comment_operation_id(&editor);
        self.prepare_comment_send(request_id, editor, operation_id);
    }

    fn comment_operation_id(&mut self, editor: &Editor) -> String {
        let key = (
            self.active_conversation_key(),
            Self::comment_key(
                &self.conversation,
                self.view.plan.as_deref(),
                &editor.target,
            ),
            match &editor.diff_anchor {
                Some(anchor) => format!("{}\0{}", anchor.revision, editor.input.text),
                None => editor.input.text.clone(),
            },
        );
        self.comment_operations
            .entry(key)
            .or_insert_with(crate::id)
            .clone()
    }

    fn prepare_comment_send(&self, request_id: u64, editor: Editor, operation_id: String) {
        let (plan, round, run) = match &editor.diff_anchor {
            Some(anchor) => (Some(anchor.plan.clone()), Some(anchor.round), None),
            None => self.comment_context(&editor.target),
        };
        let text = comment_text(&editor, &self.view);
        CommentSend {
            client: self.client.clone(),
            updates: self.updates.clone(),
            conversation: self.active_conversation_key(),
            operation_id,
            plan,
            generation: self.generation,
            request_id,
            editor,
            round,
            run,
            text,
        }
        .spawn();
    }

    fn comment_context(&self, target: &str) -> (Option<String>, Option<u32>, Option<String>) {
        let default_plan = self
            .view
            .plan
            .clone()
            .or_else(|| self.plan_view.as_ref().map(|p| p.plan_id.clone()));
        if self.plan_view.is_some()
            || target == "plan"
            || target.starts_with("plan:")
            || is_rejection_target(target)
        {
            return (default_plan, None, None);
        }
        if self.diff.is_some() && self.graph_expanded.is_some() && self.graph_tab == 2 {
            let details = self.details.as_ref();
            let round = details
                .and_then(|details| details.selected_round)
                .or_else(|| self.view.task_row_round(self.graph_expanded.as_deref()?))
                .or_else(|| {
                    details.and_then(|details| details.task.as_ref()?.get("round")?.as_u64())
                })
                .map(|round| round as u32);
            return (default_plan, round, None);
        }
        if self.diff.is_some() {
            return (default_plan, None, None);
        }
        let round = self
            .details
            .as_ref()
            .filter(|details| {
                details.task_id().is_some() && view::planning_specialist(target).is_none()
            })
            .and_then(|details| {
                details.selected_round.or_else(|| {
                    details
                        .task
                        .as_ref()
                        .and_then(|task| task["round"].as_u64())
                })
            })
            .map(|round| round as u32);
        let run_task = self
            .details
            .as_ref()
            .filter(|details| {
                details.task_id().is_none() && details.displayed_run_role() == Some(target)
            })
            .and_then(|details| details.task.as_ref());
        let run = run_task
            .and_then(|task| task["_run"].as_str())
            .map(str::to_owned);
        let plan = if let Some(run_id) = run.as_deref() {
            run_task
                .and_then(|task| task["turns"].as_array())
                .and_then(|turns| {
                    turns
                        .iter()
                        .find(|turn| turn["id"].as_str() == Some(run_id))
                        .or_else(|| turns.first())
                })
                .map_or_else(
                    || default_plan.clone(),
                    |turn| turn["plan_id"].as_str().map(str::to_owned),
                )
        } else {
            default_plan
        };
        (plan, round, run)
    }

    pub fn apply_update(&mut self, update: Update) {
        self.apply_update_inner(update);
        self.settle_attention_landing();

        self.text_selection
            .invalidate_context(&self.selection_context());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_comment_keeps_its_operation_id_for_the_same_attempt_only() {
        let mut app = App::test_app();
        let editor = |attempt: &str| {
            Editor::new(
                format!("planning-analysis:{attempt}"),
                InputBuffer::with_text("same text"),
            )
        };
        let first = app.comment_operation_id(&editor("a"));
        app.sending_comment = true;
        app.apply_update(Update::CommentResult {
            conversation: app.active_conversation_key(),
            plan: None,
            operation_id: first.clone(),
            generation: app.generation,
            request_id: app.comment_request_id,
            editor: editor("a"),
            result: Err("connection interrupted".into()),
        });
        assert_ne!(app.comment_operation_id(&editor("b")), first);
        assert_eq!(app.comment_operation_id(&editor("a")), first);
    }
}
