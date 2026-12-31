use super::super::task_change::ChangeTarget;
use super::super::*;
use super::confirm::{ConfirmAction, linked};
use crate::lean::TaskChange;
use crate::lean::preferences::{Kept, Preferences};

mod proceed;
mod recovery;

impl App {
    /// Runs a workflow action routed from the keyboard or command palette.
    /// Typed text is always chat.
    pub fn run_workflow(&mut self, command: Command) {
        let command = self.meant(command);
        self.release_opened(command);
        match command {
            Command::InterviewQuestion => self.open_interview_answer(),
            Command::Plans => self.open_plan_history(),
            Command::Plan => self.open_current_plan(),
            Command::Reject => self.open_plan_rejection(),
            Command::Resume => self.resume_plan(),
            Command::Cancel if self.has_work() => self.request_cancel(),
            Command::Cancel => self.notice = Some("✗ there is nothing to cancel".into()),
            Command::Pause | Command::Continue if !self.has_work() => {
                self.notice = Some("✗ there is nothing to pause".into());
            }
            Command::Pause => self.set_paused(true),
            Command::Continue => self.set_paused(false),
            Command::RestartOrchestrator => self.restart_orchestrator(),
            Command::Proceed => {
                self.notice = Some("Nothing is running or stopped. Press i to write.".into());
            }
            Command::Config => self.open_settings(),
            Command::TaskActions => self.open_unblock(None),
            Command::Approvals => self.next_approval_mode(),
            Command::TakeControl => self.take_control(),
            Command::NewConversation => self.new_conversation(),
            Command::SwitchConversation => self.open_conversation_picker(),
            Command::Projects => self.open_projects_picker(),
            Command::ChooseAgents => self.open_goal_agents(),
            Command::EditTask => self.open_task_change(TaskChange::Edit),
            Command::AddDependentTask => self.open_task_change(TaskChange::Add),
            Command::SplitTask => self.open_task_change(TaskChange::Split),
            Command::HoldTask => self.toggle_flow_hold(),
            Command::RetireTask => self.open_task_change(TaskChange::Retire),
            Command::AcceptPlan => self.accept_plan(),
            Command::DirectExecute => self.trigger_direct_execute(),
            Command::LinkTask => self.toggle_flow_link(),
            Command::ToggleOfficeView => self.toggle_office_view(),
            Command::WhileAway => self.repeat_report(),
            Command::ToggleNotifications => self.toggle_notifications(),
            Command::ToggleFinePixels => self.toggle_fine_pixels(),
            Command::CodeReview => self.open_code_review(),
            Command::SecurityReview => self.open_security_review(),
            Command::FocusNext(kind) => self.focus_next(kind),
            Command::Attention => self.toggle_attention(),
            Command::CommentPlan => self.open_plan_comment(None),
            Command::GroupGraph => {
                self.graph_grouping = self.graph_grouping.next();
                self.notice = Some(format!("Cards by {}", self.graph_grouping.name()));
            }
            Command::SplitView | Command::ZoomPanel
                if self.navigation.screen != Screen::Workbench =>
            {
                self.notice = Some("✗ that is for the Workbench: press w to open it".into());
            }
            Command::SplitView => self.toggle_split_view(),
            Command::ZoomPanel => self.toggle_zoom(),
            _ => {}
        }
    }

    fn has_work(&self) -> bool {
        self.view.plan.is_some()
            || !self.view.tasks.is_empty()
            || self.view.paused
            || self.is_running()
    }

    /// Starts with the look the user chose last, and remembers the next one.
    pub(in crate::lean::tui) fn keep_preferences(&mut self, kept: Kept) {
        let chosen = kept.read();
        self.office_view = chosen.office_view;
        self.fine_pixels = chosen.fine_pixels;
        self.set_notifications(chosen.notifications);
        self.preferences = Some(kept);
    }

    /// Switches the screen between the classic look and the pixel art of the
    /// office.
    pub fn toggle_office_view(&mut self) {
        self.office_view = !self.office_view;
        let notice = match (self.office_view, self.office_layout()) {
            (false, _) => "Screen style: classic".to_owned(),
            (true, true) => "Screen style: office".into(),
            (true, false) => {
                "Screen style: office (needs color and Unicode; it stays classic here)".into()
            }
        };
        self.keep_choice(notice);
    }

    /// Switches between the finest pixels and those that every font has.
    fn toggle_fine_pixels(&mut self) {
        let theme = Theme::from_env().with_fine_pixels(self.fine_pixels);
        let fine = !graph::draws_fine_pixels(&theme);
        self.fine_pixels = Some(fine);
        self.keep_choice(if fine {
            "Pixels: fine (switch back if you see boxes or question marks)".into()
        } else {
            "Pixels: coarse (every font shows them)".into()
        });
    }

    fn toggle_notifications(&mut self) {
        self.set_notifications(!self.notifications());
        let state = if self.notifications() { "on" } else { "off" };
        self.keep_choice(format!("Notifications: {state}"));
    }

    /// Remembers what the user just chose, and says so in `notice`.
    fn keep_choice(&mut self, mut notice: String) {
        let chosen = Preferences {
            office_view: self.office_view,
            notifications: self.notifications(),
            fine_pixels: self.fine_pixels,
        };
        let kept = self.preferences.as_ref().map(|kept| kept.write(chosen));
        if let Some(Err(error)) = kept {
            notice = format!("{notice} (only until you leave: {error})");
        }
        self.notice = Some(notice);
    }

    pub fn trigger_direct_execute(&mut self) {
        let trimmed = self.input.text.trim().to_owned();
        if trimmed.is_empty() {
            self.input = InputBuffer::with_text("/direct ");
            self.enter_composer();
            self.notice = Some("Enter a command after /direct and press Enter".into());
        } else if trimmed.starts_with("/direct") {
            self.submit();
        } else {
            self.input = InputBuffer::with_text(format!("/direct {trimmed}"));
            self.submit();
        }
    }

    pub fn toggle_flow_link(&mut self) {
        let Some(target) = self.active_graph_task().cloned() else {
            self.notice = Some("✗ select the task first".into());
            return;
        };
        if let Some(source_id) = self.graph_link_source.take() {
            if source_id == target.id {
                self.notice = Some("Dependency linking cancelled (same task selected).".into());
                return;
            }
            if !linked(&self.view, &source_id, &target.id) {
                self.send_link_toggle(&source_id, &target.id);
                return;
            }
            match plan_edits::toggle_dependency_edge_revision(&self.view, &source_id, &target.id) {
                Ok(_) => {
                    self.graph_link_source = Some(source_id.clone());
                    self.ask_confirmation(ConfirmAction::UnlinkDependency {
                        source: source_id,
                        target: target.id,
                    });
                }
                Err(error) => self.notice = Some(format!("✗ {error}")),
            }
        } else if plan_edits::is_locked(&target) {
            self.notice = Some(plan_edits::locked_notice(&target.id));
        } else {
            match &mut self.plan_view {
                Some(plan) => plan.graph_focused = true,
                None => self.set_focus(Focus::Graph),
            }
            self.graph_link_source = Some(target.id.clone());
            self.notice = Some(format!(
                "Link from {}: select a target and press Enter (Esc cancels)",
                target.id
            ));
        }
    }

    pub(super) fn unlink_dependency(&mut self, source: &str, target: &str) {
        self.graph_link_source = None;
        if linked(&self.view, source, target) {
            self.send_link_toggle(source, target);
        } else {
            self.notice = Some("✗ that dependency is already gone".into());
        }
    }

    fn send_link_toggle(&mut self, source: &str, target: &str) {
        let edit = plan_edits::toggle_dependency_edge_revision(&self.view, source, target);
        self.send_plan_edit(edit);
    }

    /// The task selected on what is on the screen: the plan, the Workbench
    /// or the graph.
    pub fn active_graph_task(&self) -> Option<&view::TaskRow> {
        if let Some(plan) = &self.plan_view {
            return plan.selected_task(&self.view);
        }
        let key = if self.navigation.screen == Screen::Workbench {
            self.details
                .as_ref()
                .map(|details| details.key.as_str())
                .unwrap_or(&self.selected)
        } else {
            &self.selected
        };
        let id = key.split_once(':').map_or(key, |(_, id)| id);
        self.view.task_by_id(id)
    }

    /// Opens the window in which the user says how the selected task should
    /// change, or what a new one should do.
    pub(super) fn open_task_change(&mut self, change: TaskChange) {
        self.notice = None;
        let plan = self.view.plan.clone();
        let Some(plan) = plan.filter(|_| !self.view.tasks.is_empty()) else {
            self.notice = Some("✗ there is no plan to change".into());
            return;
        };
        let task = self.active_graph_task();
        if let Some(task) = task.filter(|task| plan_edits::is_locked(task)) {
            self.notice = Some(plan_edits::locked_notice(&task.id));
            return;
        }
        if task.is_none() && change != TaskChange::Add {
            self.notice = Some("✗ select the task first".into());
            return;
        }
        let task = task.map(|task| task.id.clone());
        let target = ChangeTarget { change, plan, task }.target();
        self.open_comment_editor(target);
    }

    pub fn toggle_flow_hold(&mut self) {
        let Some(task) = self.active_graph_task() else {
            self.notice = Some("✗ select the task first".into());
            return;
        };
        self.send_plan_edit(plan_edits::toggle_hold_revision(&self.view, task));
    }

    /// Changes the plan without the planner, or says why it cannot.
    pub(super) fn send_plan_edit(&mut self, edit: plan_edits::Edit) {
        let (revision, done) = match edit {
            Ok(edit) => edit,
            Err(error) => {
                self.notice = Some(format!("✗ {error}"));
                return;
            }
        };
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.active_conversation_key();
        let request = Request::Conversation(crate::lean::daemon::ConversationRequest::RevisePlan {
            conversation: conversation.conversation.clone(),
            operation_id: Some(crate::id()),
            revision: Box::new(revision),
            request_ai_review: false,
        });
        std::thread::spawn(move || {
            let reply = client.call(&request).map_err(|error| error.to_string());
            let _ = updates.send(Update::PlanRevisionResult {
                conversation,
                done,
                reply,
            });
        });
    }

    fn open_interview_answer(&mut self) {
        self.sync_interview();
        let showable = self
            .live_question()
            .is_some_and(|form| self.question_at_head(form.event));
        let active = self.active_conversation_key();
        if let Some(form) = self
            .interview_forms
            .get_mut(&active)
            .filter(|form| !form.sent)
        {
            form.visible = true;
            if showable {
                form.summon();
            }
            self.plan_view = None;
            self.diff = None;
            self.details = None;
        } else {
            self.notice = Some("No question is waiting for an answer.".into());
        }
    }

    fn open_plan_history(&mut self) {
        self.plan_history = Some(planhistory::Browser::new());
        self.load_plan_history(0);
    }

    fn open_current_plan(&mut self) {
        if self.view.plan.is_some() || !self.view.tasks.is_empty() || !self.view.plan_doc.is_empty()
        {
            let id = self.view.plan.clone().unwrap_or_else(|| "plan".into());
            self.plan_view = Some(PlanView::new(id));
        } else {
            self.notice = Some("✗ there is no plan to view".into());
        }
    }

    pub(super) fn accept_plan(&mut self) {
        let Some(plan) = self.view.plan.clone().filter(|_| self.view.plan_proposed()) else {
            self.notice = Some("✗ there is no plan to accept".into());
            return;
        };
        if !self.view.open_plan_comments().is_empty() {
            self.notice =
                Some("✗ send the draft comments (Review) and resolve the rest first".into());
            return;
        }
        let revision_token = self.view.plan_revision_token.clone();
        self.plan_view = None;
        self.notice = Some("Accepting plan…".into());
        self.send_command(Some("plan accepted"), |conversation| {
            Request::Conversation(crate::lean::daemon::ConversationRequest::Resume {
                conversation,
                operation_id: Some(crate::id()),
                plan,
                revision_token,
            })
        });
    }

    fn resume_plan(&mut self) {
        let Some(plan) = self
            .view
            .plan
            .clone()
            .filter(|_| self.view.plan_resumable())
        else {
            self.notice = Some("✗ there is nothing to resume".into());
            return;
        };
        self.send_command(Some("plan resumed"), |conversation| {
            Request::Conversation(crate::lean::daemon::ConversationRequest::Resume {
                conversation,
                operation_id: Some(crate::id()),
                plan,
                revision_token: None,
            })
        });
    }

    fn take_control(&mut self) {
        self.send_command(
            Some("control request accepted; waiting for session state"),
            |conversation| {
                Request::Conversation(crate::lean::daemon::ConversationRequest::TakeControl {
                    conversation,
                })
            },
        );
    }

    fn request_cancel(&mut self) {
        self.ask_confirmation(ConfirmAction::CancelWork);
    }

    pub(super) fn send_cancel(&mut self) {
        self.send_command(Some("cancelled"), |conversation| {
            Request::Conversation(crate::lean::daemon::ConversationRequest::Cancel {
                conversation,
                operation_id: Some(crate::id()),
                revision_token: None,
            })
        });
    }

    fn set_paused(&mut self, paused: bool) {
        self.send_command(None, |conversation| {
            Request::Conversation(crate::lean::daemon::ConversationRequest::Pause {
                conversation,
                paused,
            })
        });
    }

    pub(in crate::lean::tui) fn send_command(
        &mut self,
        notice: Option<&'static str>,
        request: impl FnOnce(String) -> Request,
    ) {
        let conversation = self.conversation.clone();
        self.request(request(conversation), notice);
    }
}
