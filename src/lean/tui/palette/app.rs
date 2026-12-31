use super::super::{App, Focus};
use super::{Action, Command, Help, Kind, Picker};
use crate::lean::tui::app::compose;
use crate::lean::tui::view::ORCHESTRATOR;
use crate::lean::tui::{ConversationKey, InputBuffer, NavigationFocus, Screen, WorkbenchTab};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;

impl App {
    pub(in crate::lean::tui) fn help_here(&self) -> Help {
        if self.review_visible() {
            Help::Review
        } else if self.editor.is_some() {
            Help::Comment
        } else if self.plan_history.is_some() {
            Help::History
        } else if self.plan_view.is_some() {
            Help::Plan
        } else if self.diff.is_some() {
            Help::Diff
        } else if self.details.is_some() {
            Help::Details
        } else if self.navigation.background_focus == Focus::Graph {
            Help::Graph
        } else {
            Help::Chat
        }
    }

    pub fn show_help(&mut self, help: Help) {
        self.help = Some(help);
        self.help_page = 0;
        self.help_scroll = 0;
    }

    /// Opens the way of a request, the first topic of the manual.
    pub(in crate::lean::tui) fn show_first_topic(&mut self) {
        self.show_help(Help::Graph);
        self.help_page = 1;
    }

    /// Goes to the next page of the help, or back; the last one is followed by
    /// the first.
    fn turn_help(&mut self, on: bool) {
        let pages = Help::pages();
        let step = if on { 1 } else { pages - 1 };
        self.help_page = (self.help_page + step) % pages;
        self.help_scroll = 0;
    }

    /// A tap on the title turns the page.
    pub(in crate::lean::tui) fn click_help(&mut self, column: u16, row: u16) {
        let area = self.terminal_area;
        let header = self.help.map(|help| help.header(self.help_page, area));
        if let Some(header) = header.filter(|header| header.contains((column, row).into())) {
            self.turn_help(column >= header.x + header.width / 2);
        }
    }

    /// Returns true while help owns the key, including the key that closes it.
    pub(in crate::lean::tui) fn help_key(&mut self, key: KeyEvent) -> bool {
        let max_scroll = self.help_max_scroll();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.help_scroll = self.help_scroll.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.help_scroll = (self.help_scroll + 1).min(max_scroll)
            }
            KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(5),
            KeyCode::PageDown => self.help_scroll = (self.help_scroll + 5).min(max_scroll),
            KeyCode::Home => self.help_scroll = 0,
            KeyCode::End => self.help_scroll = max_scroll,
            KeyCode::Right | KeyCode::Tab => self.turn_help(true),
            KeyCode::Left | KeyCode::BackTab => self.turn_help(false),
            KeyCode::Esc | KeyCode::Char('?') => {
                self.help = None;
                self.help_scroll = 0;
                return true;
            }
            _ => {}
        }
        true
    }

    /// The picker consumes input while open and applies its selected action on Enter.
    pub(in crate::lean::tui) fn picker_key(&mut self, key: KeyEvent) -> bool {
        let Some(picker) = &mut self.picker else {
            return true;
        };
        if picker.kind == Kind::Conversations && picker.confirm_delete {
            match key.code {
                KeyCode::Char('y') => return self.delete_selected_conversation(),
                KeyCode::Char('n') | KeyCode::Esc => {
                    picker.confirm_delete = false;
                    picker.discard_work = false;
                    picker.delete_target = None;
                }
                _ => {}
            }
            return true;
        }
        match key.code {
            KeyCode::Esc => self.picker = None,
            KeyCode::Delete if picker.kind == Kind::Conversations => {
                picker.delete_target =
                    picker
                        .items(&self.view)
                        .get(picker.selected)
                        .and_then(|(_, action)| match action {
                            Action::SwitchConversation { id, project } => picker
                                .conversations
                                .iter()
                                .find(|item| item.id == *id && item.project == *project)
                                .cloned(),
                            _ => None,
                        });
                picker.confirm_delete = picker.delete_target.is_some();
                picker.discard_work = false;
            }
            KeyCode::Up => picker.move_selection(&self.view, false, 1),
            KeyCode::Down => picker.move_selection(&self.view, true, 1),
            KeyCode::PageUp => picker.move_selection(&self.view, false, 8),
            KeyCode::PageDown => picker.move_selection(&self.view, true, 8),
            KeyCode::Home => picker.move_to_endpoint(&self.view, false),
            KeyCode::End => picker.move_to_endpoint(&self.view, true),
            KeyCode::Backspace => Self::erase_picker_query(picker),
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                picker.query.push(ch);
                picker.selected = 0;
                picker.invalidate_drawn();
            }
            KeyCode::Enter => return self.pick_selected(),
            _ => {}
        }
        true
    }

    /// The wheel moves the selection and a left press on a painted item picks
    /// it, both against the last drawn frame. Everything else is consumed.
    pub(in crate::lean::tui) fn picker_mouse(&mut self, mouse: MouseEvent) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if picker.kind == Kind::Conversations && picker.confirm_delete {
            return;
        }
        let position = (mouse.column, mouse.row).into();
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if picker.drawn_box_contains(position) =>
            {
                let down = mouse.kind == MouseEventKind::ScrollDown;
                picker.move_selection(&self.view, down, 1);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(index) = picker.drawn_hit(&self.view, position) {
                    picker.selected = index;
                    self.picker_release_pending = true;
                    // No picker list offers Quit, so the loop always goes on.
                    self.pick_selected();
                }
            }
            _ => {}
        }
    }

    fn delete_selected_conversation(&mut self) -> bool {
        let selected = self
            .picker
            .as_ref()
            .and_then(|picker| picker.delete_target.clone());
        let Some(selected) = selected else {
            return true;
        };
        let Some(client) = self
            .projects
            .iter()
            .find(|project| project.path.to_string_lossy() == selected.project)
            .map(|project| project.client.clone())
            .or_else(|| self.projects.is_empty().then(|| self.client.clone()))
        else {
            self.notice = Some(format!(
                "✗ Project connection for {} is unavailable",
                selected.project
            ));
            if let Some(picker) = &mut self.picker {
                picker.confirm_delete = false;
                picker.delete_target = None;
            }
            return true;
        };
        let target_key = ConversationKey::new(client.state_dir(), &selected.id);
        if target_key == self.active_conversation_key() {
            self.notice =
                Some("Stop this session and switch to another session before deleting it.".into());
            if let Some(picker) = &mut self.picker {
                picker.confirm_delete = false;
            }
            return true;
        }
        if !self.conversation_deletions.insert(target_key.clone()) {
            return true;
        }
        let discard = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.discard_work);
        if let Some(picker) = &mut self.picker {
            picker.status = Some("Deleting session...".into());
            picker.invalidate_drawn();
            picker.confirm_delete = false;
            picker.delete_target = Some(selected.clone());
        }
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let result = client
                .call(&crate::lean::daemon::Request::Session(
                    crate::lean::daemon::SessionRequest::DeleteSession {
                        conversation: selected.id.clone(),
                        discard,
                    },
                ))
                .map_err(|error| error.to_string());
            let _ = updates.send(crate::lean::tui::Update::ConversationDeleted {
                conversation: target_key,
                project: selected.project,
                result,
            });
        });
        true
    }

    pub(in crate::lean::tui) fn apply_conversation_deleted(
        &mut self,
        conversation: ConversationKey,
        project: String,
        result: Result<serde_json::Value, String>,
    ) {
        self.conversation_deletions.remove(&conversation);
        let selected = super::ConversationItem {
            project,
            id: conversation.conversation.clone(),
            title: String::new(),
        };
        if let Some(picker) = &mut self.picker
            && picker.kind == Kind::Conversations
            && picker.delete_target.as_ref().is_some_and(|target| {
                target.id == selected.id && target.project == selected.project
            })
        {
            let unsaved = result
                .as_ref()
                .is_err_and(|error| error.contains(crate::lean::daemon::UNSAVED_WORK));
            picker.confirm_delete = unsaved;
            picker.discard_work = unsaved;
            if !unsaved {
                picker.delete_target = None;
            }
            picker.status = result.as_ref().err().cloned();
            picker.invalidate_drawn();
        }
        match result {
            Ok(reply) => {
                self.forget_place(&conversation);
                let kept = reply["kept_branch"]
                    .as_str()
                    .map_or(String::new(), |branch| {
                        format!(" Branch {branch} is kept: main does not contain it.")
                    });
                if let Some(picker) = &mut self.picker
                    && picker.kind == Kind::Conversations
                {
                    let items = picker
                        .conversations
                        .iter()
                        .filter(|item| item.id != selected.id || item.project != selected.project)
                        .cloned()
                        .collect();
                    picker.set_conversations(items, &self.view);
                }
                self.conversation_states.remove(&conversation);
                self.inspector_messages.forget(&conversation);
                self.history_bounds.remove(&conversation);
                self.conversation_drafts.remove(&conversation);
                self.interview_forms.remove(&conversation);
                self.conversation_projects.remove(&conversation);
                self.image_drafts.remove(&conversation);
                self.decision_submissions
                    .retain(|(owner, _), _| owner != &conversation);
                self.raised_options
                    .retain(|(owner, _), _| owner != &conversation);
                self.selected_decisions.remove(&conversation);
                self.forget_attention_jump(&conversation);
                self.attention.forget(&conversation);
                self.session_action_submissions.remove(&conversation);
                self.session_action_acknowledgements.remove(&conversation);
                self.send_operations
                    .retain(|(owner, _), _| owner != &conversation);
                self.comment_operations
                    .retain(|(owner, _, _), _| owner != &conversation);
                self.detail_states
                    .retain(|(owner, _), _| owner != &conversation);
                self.diff_states
                    .retain(|(owner, _), _| owner != &conversation);
                self.undelivered
                    .retain(|(owner, _), _| owner != &conversation);
                self.deleted_conversations
                    .insert(conversation, PathBuf::from(&selected.project));
                if let Some(project) = self
                    .projects
                    .iter_mut()
                    .find(|project| project.path.to_string_lossy() == selected.project)
                {
                    project
                        .conversations
                        .retain(|item| item["id"] != selected.id);
                }
                self.notice = Some(format!(
                    "Session {} ({}) and its files permanently deleted.{kept}",
                    selected.id, selected.project
                ));
            }
            Err(error) => {
                self.notice = Some(format!(
                    "Could not delete session {} ({}): {error}",
                    selected.id, selected.project
                ));
            }
        }
    }

    fn erase_picker_query(picker: &mut Picker) {
        let end = picker
            .query
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index);
        picker.query.truncate(end);
        picker.selected = 0;
        picker.invalidate_drawn();
    }

    fn pick_selected(&mut self) -> bool {
        // Guard against a stale out-of-range index (e.g. after a refresh
        // shrank the filtered list): only an in-bounds selection dispatches.
        let action = self.picker.as_ref().and_then(|picker| {
            picker
                .items(&self.view)
                .get(picker.selected)
                .map(|(_, action)| action.clone())
        });
        self.picker = None;
        self.picker_action(action)
    }

    fn picker_action(&mut self, action: Option<Action>) -> bool {
        if let Some(action) = &action {
            self.uncover_for(action);
        }
        match action {
            Some(Action::Run(command)) => self.run(command),
            Some(Action::Select(key)) => {
                self.select_picker_node(key);
                true
            }
            Some(Action::Show(entry)) => {
                self.show_picker_entry(entry);
                true
            }
            Some(Action::SwitchConversation { id, project }) => {
                self.switch_conversation(id, Some(&project));
                true
            }
            Some(Action::OpenProject(path)) => {
                self.open_project(&path);
                true
            }
            Some(Action::Address(recipient)) => {
                self.address_recipient(&recipient);
                true
            }
            None => true,
        }
    }

    /// An action that shows another surface takes the review screen off it.
    fn uncover_for(&mut self, action: &Action) {
        let stays = match action {
            Action::SwitchConversation { .. } | Action::OpenProject(_) => true,
            Action::Run(command) => draws_no_surface(self.meant(*command)),
            _ => false,
        };
        if !stays && let Some(review) = self.review.as_mut() {
            review.visible = false;
        }
    }

    fn select_picker_node(&mut self, key: String) {
        self.close_picker_views();
        self.set_focus(Focus::Graph);
        self.select_work_stage(key);
    }

    fn show_picker_entry(&mut self, entry: usize) {
        self.close_picker_views();
        self.open_details("conversation".into());
        self.navigation
            .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
        if let Some(details) = &mut self.details {
            details.prepare_workbench_details(None, WorkbenchTab::Conversation);
        }
        self.set_focus(Focus::Chat);
        self.found = Some(entry);
        self.scroll = usize::MAX;
    }

    fn close_picker_views(&mut self) {
        self.remember_workbench();
        self.navigation.screen = Screen::Graph;
        self.details = None;
        self.diff = None;
        self.plan_view = None;
    }

    fn switch_conversation(&mut self, id: String, project_path: Option<&str>) {
        if self.projects.is_empty() {
            if id != self.conversation {
                self.open(id);
            }
            return;
        }
        let selected_path = project_path
            .map(PathBuf::from)
            .or_else(|| self.conversation_owner(&self.conversation_key(&id)));
        let Some(selected_path) = selected_path else {
            self.notice = Some("✗ Session project is unknown; session was not opened".into());
            return;
        };
        let Some(index) = self.project_index(&selected_path) else {
            self.reject_unavailable_project(&selected_path);
            return;
        };
        let key = ConversationKey::new(self.projects[index].client.state_dir(), &id);
        let _ = self.switch_within_project(index, &selected_path, key);
    }

    fn address_recipient(&mut self, recipient: &str) {
        if self.navigation.focus == NavigationFocus::Composer {
            self.release_question();
            self.address_input(recipient);
            self.insert_undelivered(recipient);
            return;
        }
        let origin = (self.navigation.screen == Screen::Workbench && self.details.is_some())
            .then_some((self.navigation.focus, self.navigation.background_focus));
        self.close_picker_views();
        self.set_focus(Focus::Graph);
        self.enter_composer();
        if let Some(origin) = origin {
            self.navigation.composer_return = Some(origin);
        }
        let formatted = format!("@{recipient} ");
        let text = self.input.text.trim_end();
        if text.is_empty() {
            self.input.clear();
            self.input.insert_str(&formatted);
        } else if text.ends_with('@') {
            self.input.text.truncate(text.len() - 1);
            self.input.cursor = self.input.text.len();
            self.input.insert_str(&formatted);
        } else {
            self.input.insert_str(&format!(" @{recipient} "));
        }
        self.insert_undelivered(recipient);
    }

    /// Names who gets the written text, in place of who got it before.
    pub(in crate::lean::tui) fn address_input(&mut self, recipient: &str) {
        let text = compose::address(&self.input.text).1.to_owned();
        self.input = InputBuffer::with_text(if recipient == ORCHESTRATOR {
            text
        } else {
            format!("@{recipient} {text}")
        });
    }

    /// Run a command selected from the palette.
    pub(in crate::lean::tui) fn run(&mut self, command: Command) -> bool {
        match command {
            Command::Quit => false,
            command => {
                if command != Command::Help {
                    self.plan_history = None;
                }
                self.run_command(command);
                true
            }
        }
    }

    fn run_command(&mut self, command: Command) {
        self.release_opened(command);
        let selected = self.selected.clone();
        match command {
            Command::Find => self.picker = Some(Picker::new(Kind::Agents)),
            Command::Search => self.picker = Some(Picker::new(Kind::History)),
            Command::Details => self.open_details(selected),
            Command::ConversationDetails => self.open_details("conversation".into()),
            Command::AddressMessage => self.picker = Some(Picker::new(Kind::Recipients)),
            Command::Diff => self.open_diff(&selected),
            Command::Comment => self.open_agent_comment(&selected),
            Command::Filter => self.open_graph_filters(),
            Command::Help => self.show_help(self.help_here()),
            command => self.run_workflow(command),
        }
    }
}

/// Whether `command` leaves the view as it is, or opens something that draws
/// over it.
fn draws_no_surface(command: Command) -> bool {
    matches!(
        command,
        Command::CodeReview
            | Command::SecurityReview
            | Command::Approvals
            | Command::TakeControl
            | Command::SwitchConversation
            | Command::NewConversation
            | Command::Projects
            | Command::ToggleOfficeView
            | Command::Help
            | Command::Attention
            | Command::Pause
            | Command::Continue
            | Command::Proceed
            | Command::Resume
            | Command::RestartOrchestrator
            | Command::Cancel
            | Command::ChooseAgents
            | Command::AcceptPlan
            | Command::HoldTask
    )
}
