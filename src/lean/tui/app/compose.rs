use super::super::task_change::ChangeTarget;
use super::super::*;
use super::confirm::ConfirmAction;
use crate::lean::{RecoveryAction, TaskChange};
mod reopening;
mod send;
use reopening::reopened;
pub(in crate::lean::tui) use send::address;
use send::{CommentSend, comment_text, is_rejection_target};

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
        let recipient = address(&self.input.text).0.to_owned();
        if !self.asks_to_reopen(&recipient) {
            self.begin_chat_send();
        }
    }

    /// Whether the user has to agree first, since the message sets finished
    /// work back. The draft stays as it is.
    fn asks_to_reopen(&mut self, recipient: &str) -> bool {
        let finished = reopened(&self.view, recipient);
        if finished > 0 {
            self.ask_confirmation(ConfirmAction::Reopen { finished });
        }
        finished > 0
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

    pub(super) fn begin_chat_send(&mut self) {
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

    pub fn submit_comment(&mut self) {
        if self.reject_duplicate_comment() {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        if let Some(change) = ChangeTarget::parse(&editor.target) {
            return self.submit_change(change);
        }
        let rejecting = is_rejection_target(&editor.target);
        if editor.input.text.trim().is_empty() && !rejecting {
            return;
        }
        self.begin_comment_send(rejecting);
    }

    /// Sends the change that the user described, if it is still for the task
    /// that the window shows.
    fn submit_change(&mut self, change: ChangeTarget) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if let Some(id) = &change.task {
            let task = self.view.task_by_id(id);
            if task.is_none_or(plan_edits::is_locked) {
                self.notice = Some(match task {
                    Some(_) => plan_edits::locked_notice(id),
                    None => format!("✗ the plan has no task {id} any more"),
                });
                return;
            }
        }
        let Some(plan) = self.view.plan.clone() else {
            self.notice = Some("✗ there is no plan to change".into());
            return;
        };
        if plan != change.plan {
            editor.target = ChangeTarget { plan, ..change }.target();
            self.notice = Some("✗ the plan was replaced while you wrote: check the task above, then press Enter again.".into());
            return;
        }
        if !editor.input.text.trim().is_empty() {
            return self.begin_comment_send(false);
        }
        match (change.change, change.task) {
            (TaskChange::Retire, Some(task)) => {
                let edit = plan_edits::retire_revision(&self.view, &task);
                if edit.is_ok() {
                    self.editor = None;
                }
                self.send_plan_edit(edit);
            }
            _ => self.notice = Some("✗ write first what should change".into()),
        }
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
            || target.starts_with("change:")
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
