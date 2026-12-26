use super::super::input::{keep_stored_attempt_draft, sent_draft_is_disposable};
use super::super::review::ReviewScreen;
use super::super::*;

impl App {
    pub(super) fn apply_native_input_rejected(&mut self, update: Update) {
        match update {
            Update::NativeInputRejected {
                conversation,
                role,
                input,
                ..
            } => {
                self.recover_native_input(&conversation, &role, input);
            }
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_agent_message(&mut self, update: Update) {
        let Update::AgentMessage {
            conversation,
            recipient,
            operation,
            text,
            result,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        let receipt_view = (conversation == self.active_conversation_key()).then_some(&self.view);
        let mut drafts = self.agent_drafts.borrow_mut();
        let composer = drafts.entry((conversation, recipient)).or_default();
        if composer.operation.as_ref() != Some(&operation) {
            return;
        }
        composer.sending = false;
        match result {
            Ok(receipt) => apply_agent_receipt(composer, &text, receipt, receipt_view),
            Err(error) => composer.error = Some(error),
        }
    }

    pub(super) fn apply_interview_result(&mut self, update: Update) {
        match update {
            Update::InterviewResult {
                conversation,
                question,
                result,
            } => {
                let active_key = self.active_conversation_key();
                if let Some(form) = self
                    .interview_forms
                    .get_mut(&conversation)
                    .filter(|form| form.event == question)
                {
                    form.sending = false;
                    match result {
                        Ok(()) => {
                            form.sent = true;
                            form.error = None;
                            if conversation == active_key && self.newest_prompt_arrival().is_none()
                            {
                                self.prompt_focus = decision_queue::PromptFocus::Idle;
                            }
                            self.retire_decision(
                                &conversation,
                                decision_queue::QueueId::Question(question),
                            );
                        }
                        Err(error) => {
                            form.error = Some(error);
                            form.visible = true;
                        }
                    }
                }
            }
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_send_result(&mut self, update: Update) {
        let Update::SendResult {
            conversation,
            request_id,
            sent_text,
            result,
            ..
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        let active_key = self.active_conversation_key();
        let sent_navigation = self
            .send_navigation
            .remove(&(conversation.clone(), request_id));
        let navigate = result.is_ok()
            && conversation == active_key
            && sent_navigation == Some((self.generation, self.navigation_revision));
        let operation_key = self
            .send_operation_keys
            .remove(&(conversation.clone(), request_id))
            .unwrap_or_else(|| sent_text.clone());
        let sent_images = self
            .send_images
            .remove(&(conversation.clone(), request_id))
            .unwrap_or_default();
        if result.is_ok() {
            self.send_operations
                .remove(&(conversation.clone(), operation_key));
            if let Some(pending) = self.image_drafts.get_mut(&conversation) {
                pending.retain(|path| !sent_images.contains(path));
                if pending.is_empty() {
                    self.image_drafts.remove(&conversation);
                }
            }
            let clipboard_directory =
                attention::daemon_key(&conversation.daemon.join("clipboard-images"));
            for path in sent_images.iter().filter(|path| {
                path.parent()
                    .is_some_and(|parent| attention::daemon_key(parent) == clipboard_directory)
            }) {
                if let Err(error) = std::fs::remove_file(path) {
                    let origin = if conversation == active_key {
                        String::new()
                    } else {
                        format!(
                            " from session {} on {}",
                            conversation.conversation,
                            conversation.daemon.display()
                        )
                    };
                    self.notice = Some(format!(
                        "Sent image{origin} is durable, but temporary clipboard file {} could not be removed: {error}",
                        path.display()
                    ));
                }
            }
        }
        if conversation == active_key && request_id == self.send_request_id {
            self.finish_active_send(sent_text, result);
        } else {
            self.finish_background_send(&conversation, request_id, sent_text, result);
        }
        if navigate {
            self.open_details("conversation".into());
            let previous = self.navigation.presentation().tab;
            self.navigation
                .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
            self.navigation.focus = NavigationFocus::WorkbenchContent;
            if let Some(details) = &mut self.details {
                details.prepare_workbench_details(Some(previous), WorkbenchTab::Conversation);
            }
        }
    }

    fn finish_active_send(&mut self, sent_text: String, result: std::result::Result<(), String>) {
        self.sending = false;
        self.pending_send = None;
        match result {
            Ok(()) => self.failed_send = None,
            Err(error) => self.restore_active_send(sent_text, error),
        }
    }

    fn restore_active_send(&mut self, sent_text: String, error: String) {
        if self.input.is_empty() {
            self.input = InputBuffer::with_text(sent_text);
            self.notice = Some(format!("✗ {error} (draft restored)"));
        } else {
            self.failed_send = Some(sent_text);
            self.notice = Some(format!("✗ {error} (unsent message preserved)"));
        }
    }

    fn finish_background_send(
        &mut self,
        conversation: &ConversationKey,
        request_id: u64,
        sent_text: String,
        result: std::result::Result<(), String>,
    ) {
        let Some(state) = self
            .conversation_states
            .get_mut(conversation)
            .filter(|state| state.send_request_id == request_id)
        else {
            return;
        };
        state.sending = false;
        state.pending_send = None;
        match result {
            Ok(()) => state.failed_send = None,
            Err(_) if state.input.is_empty() => state.input = InputBuffer::with_text(sent_text),
            Err(_) => state.failed_send = Some(sent_text),
        }
    }

    pub(super) fn apply_comment_result(&mut self, update: Update) {
        let Update::CommentResult {
            conversation,
            plan,
            operation_id,
            request_id,
            editor,
            result,
            ..
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        let succeeded = result.is_ok();
        if conversation == self.active_conversation_key() && request_id == self.comment_request_id {
            self.finish_active_comment(editor, result);
        } else {
            self.finish_background_comment(
                &conversation,
                plan.as_deref(),
                request_id,
                editor,
                result,
            );
        }
        if succeeded {
            self.comment_operations
                .retain(|(owner, _, _), id| !(owner == &conversation && id == &operation_id));
        }
    }

    fn finish_active_comment(&mut self, editor: Editor, result: std::result::Result<(), String>) {
        self.sending_comment = false;
        self.pending_comment = None;
        match result {
            Ok(()) => {
                self.failed_comment = None;
                self.remove_sent_comment_draft(&editor);
            }
            Err(error) => {
                self.restore_active_comment(editor);
                self.notice = Some(format!("✗ {error} (comment draft preserved)"));
            }
        }
    }

    fn restore_active_comment(&mut self, editor: Editor) {
        // An editor takes the keys ahead of the review screen drawn over it.
        let covered = self.review_visible();
        match &mut self.editor {
            Some(active) if active.target == editor.target && active.input.is_empty() => {
                *active = editor;
            }
            None if !covered => self.editor = Some(editor),
            _ => {
                self.save_comment_editor(editor.clone());
                self.failed_comment = Some(editor);
            }
        }
    }

    fn finish_background_comment(
        &mut self,
        conversation: &ConversationKey,
        plan: Option<&str>,
        request_id: u64,
        editor: Editor,
        result: std::result::Result<(), String>,
    ) {
        let Some(state) = self
            .conversation_states
            .get_mut(conversation)
            .filter(|state| state.comment_request_id == request_id)
        else {
            return;
        };
        state.sending_comment = false;
        state.pending_comment = None;
        match result {
            Ok(()) => clear_comment_failure(state, &conversation.conversation, plan, &editor),
            Err(_) => preserve_background_comment(state, &conversation.conversation, plan, editor),
        }
    }

    pub(super) fn apply_plan_revision_result(&mut self, update: Update) {
        let Update::PlanRevisionResult {
            conversation,
            reply,
            ..
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        if conversation != self.active_conversation_key() {
            return;
        }
        match reply {
            Ok(val) => {
                self.flow_editor = None;
                self.notice = Some(if val["status"].as_str() == Some("review_started") {
                    "plan revision sent for AI review".into()
                } else {
                    "flow updated (fast-path)".into()
                });
            }
            Err(error) => {
                if let Some(editor) = &mut self.flow_editor {
                    editor.sending = false;
                    editor.error = Some(error);
                } else {
                    self.notice = Some(format!("✗ {error}"));
                }
            }
        }
    }
}

fn clear_comment_failure(
    state: &mut ConversationState,
    conversation: &str,
    plan: Option<&str>,
    sent: &Editor,
) {
    state.failed_comment = None;
    let key = App::comment_draft_key(conversation, plan, &sent.target);
    if !sent_draft_is_disposable(state.comment_drafts.get(&key), sent) {
        return;
    }
    state.comment_drafts.remove(&key);
    state.comment_draft_cursors.remove(&key);
    state.comment_draft_anchors.remove(&key);
}

fn preserve_background_comment(
    state: &mut ConversationState,
    conversation: &str,
    plan: Option<&str>,
    editor: Editor,
) {
    if state.editor.is_none() && !ReviewScreen::on_display(state.review.as_ref()) {
        state.editor = Some(editor);
        return;
    }
    let key = App::comment_draft_key(conversation, plan, &editor.target);
    let mut draft = editor.clone();
    keep_stored_attempt_draft(state.comment_drafts.get(&key), &mut draft);
    state
        .comment_draft_cursors
        .insert(key.clone(), (draft.input.cursor, draft.input.preferred_col));
    state.comment_drafts.insert(key.clone(), draft.input.text);
    if let Some(anchor) = &editor.diff_anchor {
        state.comment_draft_anchors.insert(key, anchor.clone());
    } else {
        state.comment_draft_anchors.remove(&key);
    }
    state.failed_comment = Some(editor);
}

fn apply_agent_receipt(
    composer: &mut details::Composer,
    text: &str,
    receipt: Value,
    view: Option<&View>,
) {
    composer.mail = receipt["mail"].as_u64();
    composer.delivery = Some(receipt["state"].as_str().unwrap_or("queued").to_owned());
    if composer
        .mail
        .is_some_and(|id| composer.delivery_receipts.contains(&id))
    {
        composer.delivery = Some("delivered".into());
    }
    if view.is_some_and(|view| receipt_is_delivered(composer, view)) {
        composer.delivery = Some("delivered".into());
    }
    if composer.input.text == text {
        composer.input.clear();
    }
    composer.operation = None;
    composer.error = pending_delivery_error(composer);
    composer.delivery_receipts.clear();
}

fn receipt_is_delivered(composer: &details::Composer, view: &View) -> bool {
    view.messages.iter().any(|message| {
        composer.mail.is_some_and(|id| message.id == id.to_string()) && message.state == "delivered"
    })
}

fn pending_delivery_error(composer: &details::Composer) -> Option<String> {
    composer
        .delivery_failure
        .as_ref()
        .filter(|(ids, _)| {
            composer.mail.is_some_and(|mail| ids.contains(&mail))
                && composer.delivery.as_deref() != Some("delivered")
        })
        .map(|(_, error)| error.clone())
}
