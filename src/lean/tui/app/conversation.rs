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
        let target = self.conversation_key(&conversation);
        if self.refuse_pending_deletion(&target) {
            return;
        }
        self.prepare_for_project_switch();
        if let Some(project) = self.projects.get(self.active_project) {
            self.conversation_projects
                .insert(target, project.path.clone());
        }
        self.activate_and_restore(conversation);
    }

    pub(in crate::lean::tui) fn prepare_for_project_switch(&mut self) {
        self.uncover_landing();
        self.result_fetch.cancel_document_fetch();
        if let Some(details) = self.details.as_mut() {
            details.result_loading = None;
        }
        self.save_active_conversation();
    }

    pub(in crate::lean::tui) fn activate_and_restore(&mut self, conversation: String) {
        self.activate_conversation(conversation.clone());
        let key = self.conversation_key(&conversation);
        self.restore_conversation(&key);
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        self.schedule_output_document_fetch();
        self.reset_history_recall();
        self.start_poller();
    }

    pub(in crate::lean::tui) fn refuse_pending_deletion(
        &mut self,
        conversation: &ConversationKey,
    ) -> bool {
        if self.conversation_deletions.contains(conversation) {
            self.notice = Some(format!(
                "Session {} deletion is pending; wait for its result before opening it.",
                conversation.conversation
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
        self.save_place();
        let key = self.active_conversation_key();
        if let Some(project) = self.projects.get(self.active_project) {
            self.conversation_projects
                .insert(key.clone(), project.path.clone());
        }
        self.conversation_drafts
            .insert(key.clone(), self.input.text.clone());
        self.conversation_states
            .insert(key, ConversationState::capture(self));
    }

    fn activate_conversation(&mut self, conversation: String) {
        self.cancel_pending_attention_on_switch();
        self.stop_poller.store(true, Ordering::SeqCst);
        self.generation += 1;
        self.conversation = conversation;
        self.confirm = None;
        self.workbench_sessions.clear();
        self.view = View::default();
        self.prompt_focus = decision_queue::PromptFocus::Idle;
        self.plan_history = None;
        self.composer_autofocus_opened_at = None;
        self.inspector_messages.area = Rect::default();
    }

    fn restore_conversation(&mut self, conversation: &ConversationKey) {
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

    fn restore_conversation_draft(&mut self, conversation: &ConversationKey) {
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
        self.recovery_consent = None;
        self.unblock = None;
        self.graph_filters = None;
    }

    fn reset_conversation_navigation(&mut self) {
        self.selected = ORCHESTRATOR.into();
        self.relations = Relations::default();
        self.offset = (0, 0);
        self.scroll = 0;
        self.found = None;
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
        self.telling = Default::default();
        self.graph_resize_anchors.forget();
        self.graph_collapsed.clear();
        self.graph_grouping = graph::GroupingMode::default();
        self.graph_viewport = None;
        self.graph_expanded = None;
        self.graph_tab = 0;
        self.graph_card_scroll = 0;
        self.graph_anim = None;
        self.graph_anim_anchor = None;
        self.observer = false;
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
        self.comment_drafts.clear();
        self.comment_draft_cursors.clear();
        self.comment_draft_anchors.clear();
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
        let conversation = self.active_conversation_key();
        Poller {
            client: self.client.clone(),
            updates: self.updates.clone(),
            conversation: conversation.clone(),
            generation: self.generation,
            stop,
            history_bound: self.history_bounds.entry(conversation).or_default().clone(),
        }
        .spawn();
    }

    pub(in crate::lean::tui) fn history_replay_pending(&self) -> bool {
        self.history_bounds
            .get(&self.active_conversation_key())
            .is_some_and(|bound| self.view.after < bound.load(Ordering::SeqCst))
    }

    pub(in crate::lean::tui) fn record_replay_catch_up(&mut self) {
        if self.view.after > 0 && !self.history_replay_pending() {
            self.caught_up_generation = Some(self.generation);
        }
    }

    pub(in crate::lean::tui) fn opening_replay_pending(&self) -> bool {
        self.caught_up_generation != Some(self.generation) && self.history_replay_pending()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::{self, SessionActionResult};
    use crate::lean::tui::decision_queue::{QueueId, Submit};
    use crate::lean::tui::unblock::Unblock;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn same_id_conversations_across_daemons_preserve_isolated_state_and_submissions() {
        let state_a = tempfile::tempdir().unwrap();
        let state_b = tempfile::tempdir().unwrap();
        let proj_a = tempfile::tempdir().unwrap();
        let proj_b = tempfile::tempdir().unwrap();
        let path_a = proj_a.path().canonicalize().unwrap();
        let path_b = proj_b.path().canonicalize().unwrap();

        let (seen_a_tx, seen_a_rx) = mpsc::channel::<String>();
        let listener_a = UnixListener::bind(daemon::socket(state_a.path())).unwrap();
        thread::spawn(move || {
            for stream in listener_a.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let data = if line.contains("session_action") {
                        queued_reply()
                    } else {
                        json!({"events": [], "idle": true})
                    };
                    let _ = seen_a_tx.send(line);
                    let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
                }
            }
        });

        let (seen_b_tx, seen_b_rx) = mpsc::channel::<Value>();
        let listener_b = UnixListener::bind(daemon::socket(state_b.path())).unwrap();
        thread::spawn(move || {
            for stream in listener_b.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                    let op = parsed["request"]["op"].as_str().unwrap_or_default();
                    let data = if op == "events" {
                        json!({"events": [], "idle": true})
                    } else {
                        let _ = seen_b_tx.send(parsed.clone());
                        if op == "session_action" {
                            queued_reply()
                        } else {
                            json!({"ok": true})
                        }
                    };
                    let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
                }
            }
        });

        let client_a = Client::at(state_a.path());
        let client_b = Client::at(state_b.path());
        let (mut app, updates) = App::test_app_with_client(client_a.clone());
        app.projects = vec![
            workspace::ProjectConn::new(path_a.clone(), client_a.clone()),
            workspace::ProjectConn::new(path_b.clone(), client_b.clone()),
        ];
        app.active_project = 0;
        app.project = app.projects[0].name.clone();
        app.conversation = "shared-conv".into();

        let key_a = ConversationKey::new(state_a.path(), "shared-conv");
        let key_b = ConversationKey::new(state_b.path(), "shared-conv");
        assert_ne!(key_a, key_b);

        app.input = InputBuffer::with_text("draft A 👩‍💻");
        app.view.plan = Some("plan-a".into());
        let anchor_a = DiffCommentAnchor {
            plan: "plan-a".into(),
            round: 2,
            revision: "rev-a".into(),
        };
        let mut comment_input_a = InputBuffer::with_text("comment A");
        comment_input_a.cursor = 4;
        comment_input_a.preferred_col = Some(4);
        app.save_comment_editor(Editor {
            target: "worker:t1".into(),
            input: comment_input_a,
            diff_anchor: Some(anchor_a.clone()),
        });
        app.editor = Some(Editor {
            target: "plan:plan-a".into(),
            input: InputBuffer::with_text("open editor A"),
            diff_anchor: None,
        });
        let img_a = path_a.join("img-a.png");
        app.image_drafts.insert(key_a.clone(), vec![img_a.clone()]);
        app.set_focus(Focus::Graph);
        app.open_details("worker:t1".into());
        app.details.as_mut().unwrap().query = "search A".into();
        app.details.as_mut().unwrap().scroll = 17;
        app.found = Some(3);
        app.graph_filters = Some(Default::default());
        app.graph_expanded = Some("worker:t1".into());
        app.graph_tab = 1;
        app.graph_card_scroll = 4;
        app.view.apply(&session_completed(4));
        assert!(app.select_session_action(0));
        app.unblock = Some(Unblock::auditor("plan-a", "reason A"));
        app.view.interview_question = Some((
            10,
            serde_json::from_value(json!({
                "id": "q1",
                "context": "Context A",
                "question": "Question A?",
                "options": [{"label": "Opt A1"}, {"label": "Opt A2"}]
            }))
            .unwrap(),
        ));
        app.sync_interview();
        app.interview_forms
            .get_mut(&key_a)
            .unwrap()
            .paste("interview answer A");
        app.raise_head_option(&QueueId::Question(10), 1);
        app.decision_submissions.insert(
            (key_a.clone(), QueueId::Approval("req-1".into())),
            Submit::Sending {
                operation_id: "op-a".into(),
                answer: "allow".into(),
            },
        );
        app.history_bounds
            .entry(key_a.clone())
            .or_default()
            .store(50, Ordering::SeqCst);
        app.view.after = 10;
        assert!(app.history_replay_pending());

        app.switch_project(1, Some("shared-conv".into()));

        assert_eq!(app.active_project, 1);
        assert_eq!(app.active_conversation_key(), key_b);
        assert_eq!(app.conversation_projects.get(&key_a), Some(&path_a));
        assert_eq!(app.conversation_projects.get(&key_b), Some(&path_b));
        assert_eq!(
            app.conversation_drafts.get(&key_a).map(String::as_str),
            Some("draft A 👩‍💻")
        );
        assert_eq!(app.conversation_states[&key_a].input.text, "draft A 👩‍💻");
        assert_eq!(
            app.conversation_states[&key_a]
                .editor
                .as_ref()
                .map(|e| e.input.text.as_str()),
            Some("open editor A")
        );
        assert_eq!(app.conversation_states[&key_a].found, Some(3));

        assert!(app.input.is_empty());
        assert!(app.editor.is_none());
        assert!(app.details.is_none());
        assert!(app.comment_drafts.is_empty());
        assert!(app.unblock.is_none());
        assert!(app.graph_filters.is_none());
        assert!(app.graph_expanded.is_none());
        assert_eq!((app.graph_tab, app.graph_card_scroll), (0, 0));
        assert!(!app.session_action_submissions.contains_key(&key_b));
        assert!(!app.image_drafts.contains_key(&key_b));
        assert!(!app.interview_forms.contains_key(&key_b));
        assert!(!app.history_replay_pending());
        assert_eq!(
            app.submission(&QueueId::Approval("req-1".into())),
            Submit::Idle
        );

        app.input = InputBuffer::with_text("draft B");
        let img_b = path_b.join("img-b.png");
        app.image_drafts.insert(key_b.clone(), vec![img_b.clone()]);
        app.history_bounds
            .entry(key_b.clone())
            .or_default()
            .store(5, Ordering::SeqCst);
        app.view.after = 5;
        app.view.apply(&json!({
            "seq": 5,
            "kind": "approval_requested",
            "payload": {
                "request": "req-1",
                "role": "worker:t1",
                "provider": "codex",
                "summary": "Allow B?",
                "decider": "user",
                "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]
            }
        }));
        app.set_focus(Focus::Chat);
        app.confirm_head_option(0);
        let rpc_b = seen_b_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("B client must receive approval answer");
        assert_eq!(rpc_b["request"]["op"], "answer_approval");
        assert_eq!(rpc_b["request"]["conversation"], "shared-conv");
        assert_eq!(rpc_b["request"]["request"], "req-1");
        while let Ok(line) = seen_a_rx.try_recv() {
            assert!(
                !line.contains("answer_approval"),
                "A client must not receive B's approval answer: {line}"
            );
        }
        app.view.apply(&session_completed(6));
        assert!(app.select_session_action(0));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !(app.session_action_acknowledgements.len() == 2
                && matches!(
                    app.submission(&QueueId::Approval("req-1".into())),
                    Submit::Accepted { .. }
                ))
        {
            if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
                app.apply_update(update);
            }
        }
        assert!(matches!(
            app.submission(&QueueId::Approval("req-1".into())),
            Submit::Accepted { .. }
        ));
        assert_eq!(
            app.decision_submissions
                .get(&(key_a.clone(), QueueId::Approval("req-1".into()))),
            Some(&Submit::Sending {
                operation_id: "op-a".into(),
                answer: "allow".into(),
            })
        );
        for (key, completion) in [(&key_a, 4), (&key_b, 6)] {
            assert_eq!(
                app.session_action_submissions[key]
                    .keys()
                    .collect::<Vec<_>>(),
                [&completion]
            );
            assert!(matches!(
                app.session_action_submissions[key][&completion][0].result,
                Some(SessionActionResult::Queued { message: 7 })
            ));
        }
        assert_ne!(
            app.session_action_acknowledgements[&key_a][&7],
            app.session_action_acknowledgements[&key_b][&7]
        );

        app.view.plan = Some("plan-b".into());
        app.save_comment_editor(Editor {
            target: "worker:t1".into(),
            input: InputBuffer::with_text("comment B"),
            diff_anchor: None,
        });
        app.set_focus(Focus::Graph);
        app.open_details("worker:t1".into());
        app.details.as_mut().unwrap().query = "search B".into();
        app.details.as_mut().unwrap().scroll = 3;
        app.found = Some(8);
        app.editor = Some(Editor {
            target: "plan:plan-b".into(),
            input: InputBuffer::with_text("open editor B"),
            diff_anchor: None,
        });
        app.view.interview_question = Some((
            20,
            serde_json::from_value(json!({
                "id": "q2",
                "context": "Context B",
                "question": "Question B?",
                "options": [{"label": "Opt B1"}, {"label": "Opt B2"}]
            }))
            .unwrap(),
        ));
        app.sync_interview();
        app.interview_forms
            .get_mut(&key_b)
            .unwrap()
            .paste("interview answer B");
        app.unblock = Some(Unblock::orchestrator());

        app.switch_to_conversation(&key_a, None).unwrap();

        assert_eq!(app.active_project, 0);
        assert_eq!(app.active_conversation_key(), key_a);
        assert_eq!(app.input.text, "draft A 👩‍💻");
        assert_eq!(
            app.editor.as_ref().map(|e| e.input.text.as_str()),
            Some("open editor A")
        );
        assert_eq!(app.image_drafts.get(&key_a), Some(&vec![img_a]));
        assert_eq!(app.navigation.screen, Screen::Workbench);
        assert_eq!(app.navigation.background_focus, Focus::Graph);
        assert_eq!(
            app.details
                .as_ref()
                .map(|d| (d.key.as_str(), d.query.as_str(), d.scroll)),
            Some(("worker:t1", "search A", 17))
        );
        assert_eq!(app.found, Some(3));
        assert!(app.graph_filters.is_some());
        assert_eq!(app.graph_expanded.as_deref(), Some("worker:t1"));
        assert_eq!((app.graph_tab, app.graph_card_scroll), (1, 4));
        assert_eq!(app.unblock, Some(Unblock::auditor("plan-a", "reason A")));
        assert_eq!(app.interview_forms[&key_a].input.text, "interview answer A");
        assert!(app.history_replay_pending());
        assert_eq!(app.history_bounds[&key_a].load(Ordering::SeqCst), 50);
        assert_eq!(app.history_bounds[&key_b].load(Ordering::SeqCst), 5);
        app.view.plan = Some("plan-a".into());
        let (restored_comment, restored_anchor) = app.restore_comment_draft("worker:t1");
        assert_eq!(restored_comment.text, "comment A");
        assert_eq!(restored_comment.cursor, 4);
        assert_eq!(restored_anchor, Some(anchor_a));

        app.switch_project(1, Some("shared-conv".into()));
        assert_eq!(app.active_conversation_key(), key_b);
        assert_eq!(app.input.text, "draft B");
        assert_eq!(
            app.editor.as_ref().map(|e| e.input.text.as_str()),
            Some("open editor B")
        );
        assert_eq!(app.image_drafts.get(&key_b), Some(&vec![img_b]));
        assert_eq!(
            app.details
                .as_ref()
                .map(|d| (d.query.as_str(), d.scroll, d.conversation_key())),
            Some(("search B", 3, key_b.clone()))
        );
        assert_eq!(app.found, Some(8));
        assert_eq!(app.unblock, Some(Unblock::orchestrator()));
        assert_eq!(app.interview_forms[&key_b].input.text, "interview answer B");
        assert_eq!(app.history_bounds[&key_b].load(Ordering::SeqCst), 5);
        app.view.plan = Some("plan-b".into());
        assert_eq!(app.restore_comment_draft("worker:t1").0.text, "comment B");
        assert!(matches!(
            app.decision_submissions
                .get(&(key_b.clone(), QueueId::Approval("req-1".into()))),
            Some(Submit::Accepted { .. })
        ));

        app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.unblock.is_none());
        let mut picker = Picker::new(Kind::Conversations);
        picker.conversations.push(palette::ConversationItem {
            id: "shared-conv".into(),
            project: path_a.to_string_lossy().into_owned(),
            title: "Project A shared".into(),
        });
        app.picker = Some(picker);
        assert!(app.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert_eq!(app.active_conversation_key(), key_a);
        assert_eq!(app.input.text, "draft A 👩‍💻");
        assert_eq!(app.interview_forms[&key_a].input.text, "interview answer A");
    }

    fn queued_reply() -> Value {
        serde_json::to_value(SessionActionResult::Queued { message: 7 }).unwrap()
    }

    fn session_completed(seq: u64) -> Value {
        json!({
            "seq": seq,
            "kind": "session_completed",
            "payload": {"branch": "antislop/session/queue", "summary": "Done"}
        })
    }
}
