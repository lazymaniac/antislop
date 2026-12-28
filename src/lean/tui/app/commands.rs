use super::super::*;
use super::confirm::{ConfirmAction, linked};
use crate::lean::preferences::{Kept, Preferences};

mod recovery;

impl App {
    /// Runs a workflow action routed from the keyboard or command palette.
    /// Typed text is always chat.
    pub fn run_workflow(&mut self, command: Command) {
        self.release_opened(command);
        match command {
            Command::InterviewQuestion => self.open_interview_answer(),
            Command::Plans => self.open_plan_history(),
            Command::Plan => self.open_current_plan(),
            Command::Reject => self.open_plan_rejection(),
            Command::Resume => self.resume_plan(),
            Command::Cancel if self.has_work() => self.request_cancel(),
            Command::Cancel => self.notice = Some("✗ there is nothing to cancel".into()),
            Command::Pause | Command::Continue | Command::PauseOrContinue if !self.has_work() => {
                self.notice = Some("✗ there is nothing to pause".into());
            }
            Command::Pause => self.set_paused(true),
            Command::Continue => self.set_paused(false),
            Command::PauseOrContinue => self.set_paused(!self.view.paused),
            Command::Config => self.open_config(),
            Command::TaskActions => self.open_unblock(None),
            Command::ApprovalsSupervised => self.set_approval_mode("supervised"),
            Command::ApprovalsAutonomous => self.set_approval_mode("autonomous"),
            Command::ApprovalsAutomatic => self.set_approval_mode("automatic"),
            Command::TakeControl => self.take_control(),
            Command::NewConversation => self.new_conversation(),
            Command::SwitchConversation => self.open_conversation_picker(),
            Command::Projects => self.open_projects_picker(),
            Command::SelectTeam(team) => self.apply_rigor_team(team),
            Command::OpenRigorPicker => {
                if self.view.team_recommended {
                    self.rigor_recommendations_shown
                        .insert(self.active_conversation_key());
                }
                self.picker = Some(Picker::rigor(&self.view));
            }
            Command::EditTask => self.open_flow_edit(),
            Command::AddDependentTask => self.open_flow_add_dependent(),
            Command::SplitTask => self.open_flow_split(),
            Command::HoldTask => self.toggle_flow_hold(),
            Command::RetireTask => self.open_flow_retire(),
            Command::SteerAgent => self.open_live_steer(),
            Command::AcceptPlan => self.accept_plan(),
            Command::DirectExecute => self.trigger_direct_execute(),
            Command::LinkTask => self.toggle_flow_link(),
            Command::ToggleOfficeView => self.toggle_office_view(),
            Command::WhileAway => self.repeat_report(),
            Command::ToggleNotifications => self.toggle_notifications(),
            Command::ToggleFinePixels => self.toggle_fine_pixels(),
            Command::CodeReview => self.open_code_review(),
            Command::FocusNext(kind) => self.focus_next(kind),
            Command::Attention => self.toggle_attention(),
            _ => {}
        }
    }

    fn has_work(&self) -> bool {
        self.view.plan.is_some()
            || !self.view.tasks.is_empty()
            || self.view.paused
            || (self.view.after > 0 && !self.view.idle)
            || self.view.agents.values().any(|agent| agent.running)
    }

    /// Starts with the look the user chose last, and remembers the next one.
    pub(in crate::lean::tui) fn keep_preferences(&mut self, kept: Kept) {
        let chosen = kept.read();
        self.office_view = chosen.office_view;
        self.fine_pixels = chosen.fine_pixels;
        self.set_notifications(chosen.notifications);
        self.preferences = Some(kept);
    }

    /// Switches the graph cards between the classic look and the office look.
    pub fn toggle_office_view(&mut self) {
        self.office_view = !self.office_view;
        let notice = match (self.office_view, self.office_layout()) {
            (false, _) => "Graph style: classic".to_owned(),
            (true, true) => "Graph style: office".into(),
            (true, false) => {
                "Graph style: office (needs color and Unicode; cards stay classic here)".into()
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
            self.notice = Some("No task is selected on the Canvas".into());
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
            match flow_editor::toggle_dependency_edge_revision(&self.view, &source_id, &target.id) {
                Ok(_) => {
                    self.graph_link_source = Some(source_id.clone());
                    self.ask_confirmation(ConfirmAction::UnlinkDependency {
                        source: source_id,
                        target: target.id,
                    });
                }
                Err(error) => self.notice = Some(format!("✗ {error}")),
            }
        } else {
            self.set_focus(Focus::Graph);
            self.graph_link_source = Some(target.id.clone());
            self.notice = Some(format!(
                "Link from {}: select a target and press Enter/l (Esc cancels)",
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
        match flow_editor::toggle_dependency_edge_revision(&self.view, source, target) {
            Ok((revision, message)) => {
                let title = self
                    .view
                    .tasks
                    .iter()
                    .find(|task| task.id == target)
                    .map(|task| task.title.clone())
                    .unwrap_or_default();
                self.notice = Some(format!("✓ {message}"));
                self.send_flow_revision(revision, false, target.to_owned(), title);
            }
            Err(error) => self.notice = Some(format!("✗ {error}")),
        }
    }

    pub(in crate::lean::tui) fn sync_rigor_recommendation(&mut self) {
        if self.view.team_recommended
            && !self.observer
            && self
                .rigor_recommendations_shown
                .insert(self.active_conversation_key())
            && self.notice.is_none()
        {
            self.notice = Some(format!(
                "Rigor recommendation: {} · {} · M to review rigor",
                self.view.team.map_or("feature", |team| team.name()),
                self.view.team_reason
            ));
        }
    }

    pub fn apply_rigor_team(&mut self, team: crate::lean::tasks::Team) {
        let name = team.name().to_owned();
        self.send_command(Some("workflow rigor updated"), move |conversation| {
            Request::Conversation(crate::lean::daemon::ConversationRequest::SelectTeam {
                conversation,
                team: name,
                reason: "Selected by user in UI".into(),
            })
        });
    }

    pub fn active_graph_task(&self) -> Option<&view::TaskRow> {
        let key = if self.navigation.screen == Screen::Workbench {
            self.details
                .as_ref()
                .map(|details| details.key.as_str())
                .unwrap_or(&self.selected)
        } else {
            &self.selected
        };
        let id = key.split_once(':').map_or(key, |(_, id)| id);
        self.view.tasks.iter().find(|task| task.id == id)
    }

    pub fn open_flow_edit(&mut self) {
        let Some(task) = self.active_graph_task().cloned() else {
            self.notice = Some("No task is selected on the Canvas to edit".into());
            return;
        };
        self.flow_editor = Some(flow_editor::FlowEditor::edit_task(&self.view, &task));
    }

    pub fn open_flow_add_dependent(&mut self) {
        if self.view.plan.is_none() && self.view.tasks.is_empty() {
            self.notice = Some("No active plan for adding a task".into());
            return;
        };
        let after_id = self
            .active_graph_task()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        self.flow_editor = Some(flow_editor::FlowEditor::add_dependent(
            &self.view, &after_id,
        ));
    }

    pub fn open_flow_split(&mut self) {
        let Some(task) = self.active_graph_task().cloned() else {
            self.notice = Some("No task is selected on the Canvas to split".into());
            return;
        };
        self.flow_editor = Some(flow_editor::FlowEditor::split_task(&self.view, &task));
    }

    pub fn open_flow_retire(&mut self) {
        let Some(task) = self.active_graph_task().cloned() else {
            self.notice = Some("No task is selected on the Canvas to retire".into());
            return;
        };
        self.flow_editor = Some(flow_editor::FlowEditor::retire_task(&task));
    }

    pub fn open_flow_retire_task(&mut self, task_id: &str) {
        let Some(task) = self.view.tasks.iter().find(|t| t.id == task_id).cloned() else {
            self.notice = Some(format!("Task not found: {task_id}"));
            return;
        };
        self.flow_editor = Some(flow_editor::FlowEditor::retire_task(&task));
    }

    pub fn toggle_flow_hold(&mut self) {
        let Some(task) = self.active_graph_task().cloned() else {
            self.notice = Some("No task is selected on the Canvas".into());
            return;
        };
        match flow_editor::toggle_hold_revision(&self.view, &task) {
            Ok((revision, request_ai_review)) => {
                self.send_flow_revision(revision, request_ai_review, task.id, task.title);
            }
            Err(error) => self.notice = Some(format!("✗ {error}")),
        }
    }

    pub fn open_live_steer(&mut self) {
        let key = if self.navigation.screen == Screen::Workbench {
            self.details
                .as_ref()
                .map(|details| details.key.clone())
                .unwrap_or_else(|| ORCHESTRATOR.into())
        } else {
            self.selected_work_stage()
                .unwrap_or_else(|| ORCHESTRATOR.into())
        };
        let origin = if self.navigation.screen == Screen::Graph {
            (NavigationFocus::Graph, Focus::Graph)
        } else {
            (self.navigation.focus, self.navigation.background_focus)
        };
        self.graph_expanded = None;
        self.open_details(key);
        if let Some(details) = &mut self.details {
            details.editing = true;
            let composer_key = details.composer_key();
            details.drafts.borrow_mut().entry(composer_key).or_default();
            self.enter_composer();
            if origin.0 != NavigationFocus::Composer {
                self.navigation.composer_return = Some(origin);
            }
        }
    }

    pub fn send_flow_revision(
        &self,
        revision: crate::lean::store::PlanRevision,
        request_ai_review: bool,

        task_id: String,
        task_title: String,
    ) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.active_conversation_key();
        let generation = self.generation;
        let rev_for_req = revision.clone();
        std::thread::spawn(move || {
            let reply = client
                .call(&Request::Conversation(
                    crate::lean::daemon::ConversationRequest::RevisePlan {
                        conversation: conversation.conversation.clone(),
                        operation_id: Some(crate::id()),
                        revision: Box::new(rev_for_req),
                        request_ai_review,
                    },
                ))
                .map_err(|error| error.to_string());
            let _ = updates.send(Update::PlanRevisionResult {
                conversation,
                generation,
                revision,
                request_ai_review,
                task_id,
                task_title,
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
