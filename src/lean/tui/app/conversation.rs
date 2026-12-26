use super::super::*;
mod poller;
use poller::Poller;

impl App {
    pub fn help_max_scroll(&self) -> usize {
        if let Some(help) = self.help {
            help.max_scroll(self.terminal_area)
        } else {
            0
        }
    }

    pub fn open(&mut self, conversation: String) {
        if self.refuse_pending_deletion(&conversation) {
            return;
        }
        if let Some(project) = self.projects.get(self.active_project) {
            self.conversation_projects
                .insert(conversation.clone(), project.path.clone());
        }
        self.result_fetch.cancel_document_fetch();
        if let Some(details) = self.details.as_mut() {
            details.result_loading = None;
        }
        self.save_active_conversation();
        self.activate_conversation(conversation.clone());
        self.restore_conversation(&conversation);
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        self.schedule_output_document_fetch();
        self.reset_history_recall();
        self.start_poller();
    }

    pub(in crate::lean::tui) fn refuse_pending_deletion(&mut self, conversation: &str) -> bool {
        if self
            .conversation_deletions
            .iter()
            .any(|(_, id)| id == conversation)
        {
            self.notice = Some(format!(
                "Session {conversation} deletion is pending; wait for its result before opening it."
            ));
            true
        } else {
            false
        }
    }

    fn save_active_conversation(&mut self) {
        self.remember_workbench();
        if self.conversation.is_empty() {
            return;
        }
        if let Some(project) = self.projects.get(self.active_project) {
            self.conversation_projects
                .insert(self.conversation.clone(), project.path.clone());
        }
        self.conversation_drafts
            .insert(self.conversation.clone(), self.input.text.clone());
        self.conversation_states
            .insert(self.conversation.clone(), ConversationState::capture(self));
    }

    fn activate_conversation(&mut self, conversation: String) {
        self.stop_poller.store(true, Ordering::SeqCst);
        self.generation += 1;
        self.conversation = conversation;
        self.confirm = None;
        self.workbench_sessions.clear();
        self.view = View::default();
        self.prompt_focus = decision_queue::PromptFocus::Idle;
        self.plan_history = None;
        self.composer_autofocus_opened_at = None;
    }

    fn restore_conversation(&mut self, conversation: &str) {
        if let Some(state) = self.conversation_states.get(conversation).cloned() {
            state.restore(self);
        } else {
            self.restore_conversation_draft(conversation);
            self.initialize_new_conversation();
        }
        if self.navigation.presentation().pinned {
            self.fetch_workbench_sessions();
        }
    }

    fn restore_conversation_draft(&mut self, conversation: &str) {
        let draft = self
            .conversation_drafts
            .get(conversation)
            .cloned()
            .unwrap_or_default();
        self.input = InputBuffer::with_text(draft);
    }

    fn initialize_new_conversation(&mut self) {
        self.clear_conversation_overlays();
        self.reset_conversation_navigation();
        self.reset_conversation_requests();
        self.reset_conversation_delivery();
        self.composer_autofocus_opened_at = Some((self.generation, self.navigation_revision));
    }

    fn clear_conversation_overlays(&mut self) {
        self.details = None;
        self.diff = None;
        self.plan_view = None;
        self.editor = None;
        self.flow_editor = None;
        self.graph_link_source = None;
        self.agent_menu = None;
        self.confirm = None;
    }

    fn reset_conversation_navigation(&mut self) {
        self.selected = ORCHESTRATOR.into();
        self.relations = Relations::default();
        self.offset = (0, 0);
        self.scroll = 0;
        // These maps belong to the active conversation; its snapshot was saved
        // before activation, including the legacy Details adapter memory.
        self.workbench_memory.clear();
        self.details_scroll_memory.clear();
        self.details_query_memory.clear();
        self.navigation = NavigationState::default();
        self.set_focus(Focus::Graph);
        self.graph_scope = Scope::default();
        self.graph_visibility_exception = None;
        self.graph_revealed = None;
        self.graph_follow = Default::default();
        self.graph_resize_anchors.forget();
        self.graph_collapsed.clear();
        self.graph_grouping = graph::GroupingMode::default();
        self.graph_viewport = None;
    }

    fn reset_conversation_requests(&mut self) {
        self.task_request_id = 0;
        self.diff_request_id = 0;
    }

    fn reset_conversation_delivery(&mut self) {
        self.sending = false;
        self.pending_send = None;
        self.send_request_id = 0;
        self.failed_send = None;
        self.sending_comment = false;
        self.pending_comment = None;
        self.comment_request_id = 0;
        self.failed_comment = None;
    }

    fn reset_history_recall(&mut self) {
        self.input_shown = 0;
        self.picker = None;
        self.help = None;
        self.help_scroll = 0;
        self.history_index = None;
        self.history_draft.clear();
        self.history_draft_cursor = 0;
        self.history_draft_preferred_col = None;
        self.history_item_cursors.clear();
    }

    fn start_poller(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        self.stop_poller = stop.clone();
        Poller {
            client: self.client.clone(),
            updates: self.updates.clone(),
            conversation: self.conversation.clone(),
            generation: self.generation,
            stop,
            history_bound: self
                .history_bounds
                .entry(self.conversation.clone())
                .or_default()
                .clone(),
        }
        .spawn();
    }

    pub(in crate::lean::tui) fn history_replay_pending(&self) -> bool {
        self.history_bounds
            .get(&self.conversation)
            .is_some_and(|bound| self.view.after < bound.load(Ordering::SeqCst))
    }

    pub(in crate::lean::tui) fn new_conversation(&mut self) {
        let Some(request_id) = self.new_conversation_request_id.checked_add(1) else {
            self.notice = Some("✗ too many session creation requests in this window".into());
            return;
        };
        self.new_conversation_request_id = request_id;
        let generation = self.generation;
        let client = self.client.clone();
        let state_dir = client.state_dir().to_path_buf();
        let project = self
            .projects
            .get(self.active_project)
            .map(|conn| conn.path.clone())
            .unwrap_or_default();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let request = if project.as_os_str().is_empty() {
                crate::lean::daemon::ControlRequest::Start
            } else {
                crate::lean::daemon::ControlRequest::StartIn {
                    project: project.to_string_lossy().into_owned(),
                }
            };
            let result = client
                .call(&Request::Control(request))
                .map_err(|error| error.to_string())
                .and_then(|conversation| {
                    conversation["id"]
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| "daemon returned a session without an id".to_owned())
                });
            let update = Update::ConversationCreated {
                project,
                state_dir,
                request_id,
                generation,
                result,
            };
            let _ = updates.send(update);
        });
    }
}
