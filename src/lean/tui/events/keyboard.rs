use super::super::input_owner::{InputKind, InputOwner, Mode};
use super::super::keymap;
use super::super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

mod graph_keys;
#[cfg(test)]
mod tests;

impl App {
    pub(in crate::lean::tui) fn key_inner(&mut self, key: KeyEvent) -> bool {
        self.sync_interview();
        if key.code == KeyCode::Esc
            && let Some(editor) = self
                .config_editor
                .as_mut()
                .filter(|editor| editor.visible && editor.pending)
        {
            // Help, pickers, and the config's own overlays can consume Escape
            // before ConfigEditor::key sees it. Mark the request reply now so
            // none of those paths can replace an unsaved draft.
            editor.preserve_on_reply = true;
        }
        if self.step_agent_key(key) {
            return true;
        }
        if self.native_focused() {
            self.route_native_key(key);
            return true;
        }
        if self.picker.is_none() {
            self.found = None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return false;
        }
        self.sync_rigor_recommendation();
        self.text_selection
            .invalidate_context(&self.selection_context());
        let owner = self.input_owner(InputKind::Key);
        match owner {
            InputOwner::Confirm => return self.confirm_key(key),
            InputOwner::Help => return self.help_key(key),
            InputOwner::Picker => return self.picker_key(key),
            InputOwner::Attention => {
                if keymap::plain_char(key) == Some('?') {
                    self.show_help(self.help_here());
                } else {
                    self.attention_key(key);
                }
                return true;
            }
            InputOwner::Config => return self.route_config(key),
            InputOwner::History => return self.route_history(key),
            InputOwner::Flow => {
                self.route_flow_editor(key);
                return true;
            }
            InputOwner::Filters => {
                self.route_graph_filters(key);
                return true;
            }
            InputOwner::AgentMenu => {
                self.route_agent_menu(key);
                return true;
            }
            InputOwner::Consent | InputOwner::Recovery => {
                self.route_unblock(key);
                return true;
            }
            _ => {}
        }
        if self.opens_attention(&key) {
            self.toggle_attention();
            return true;
        }
        if owner == InputOwner::Review {
            return self.review_key(key);
        }
        if matches!(
            owner,
            InputOwner::Navigation | InputOwner::Composer | InputOwner::Decision
        ) && self.scroll_completion_error(key)
        {
            return true;
        }
        if owner == InputOwner::Composer && self.tab_focuses_offer(key) {
            return true;
        }
        if owner == InputOwner::Composer
            && let Some(result) = self.route_head_keys(key)
        {
            return result;
        }
        if self.mode() == Mode::Text {
            return self.route_text(owner, key);
        }
        match owner {
            InputOwner::Interview => return self.route_question_rows(key),
            InputOwner::Decision => return self.route_focused_decision(key),
            InputOwner::Plan => return self.route_plan_surface(key),
            _ => {}
        }
        if self.route_surface_key(key) {
            return true;
        }
        if let Some(binding) = keymap::global(key) {
            return self.run_global(binding.command);
        }
        self.route_base_movement(key)
    }

    fn step_agent_key(&mut self, key: KeyEvent) -> bool {
        if self.navigation.screen != Screen::Workbench
            || self.graph_expanded.is_some()
            || self.native_input_blocked()
            || key.modifiers != KeyModifiers::SHIFT
            || !matches!(key.code, KeyCode::Up | KeyCode::Down)
        {
            return false;
        }
        self.workbench_step_agent(key.code == KeyCode::Down);
        true
    }

    fn route_text(&mut self, owner: InputOwner, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && key.code == KeyCode::Char('y')
            && !self.selection_blocked()
        {
            self.pending_clipboard = self.text_selection.text();
            return true;
        }
        match owner {
            InputOwner::Editor => self.editor_key(key),
            InputOwner::Interview => self.route_interview(key),
            InputOwner::DetailsInput => {
                self.details_key(key);
            }
            InputOwner::Composer => return self.route_composer(key),
            _ => {}
        }
        true
    }

    fn route_composer(&mut self, key: KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                if self.history_index.is_some() {
                    self.chat_escape();
                }
                self.leave_composer();
            }
            KeyCode::Char('r') if control => self.picker = Some(Picker::new(Kind::Recipients)),
            KeyCode::Char('t') if control => {
                use crate::lean::store::Delivery;
                self.navigation.session_delivery = match self.navigation.session_delivery {
                    Delivery::Queue => Delivery::Steer,
                    Delivery::Steer => Delivery::Interrupt,
                    Delivery::Interrupt => Delivery::Queue,
                };
            }
            _ => return self.chat_key(key),
        }
        true
    }

    fn route_question_rows(&mut self, key: KeyEvent) -> bool {
        if let Some(command) = passes_a_prompt(key) {
            return self.run_global(command);
        }
        if keymap::plain_char(key).is_some_and(|ch| !ch.is_ascii_digit()) {
            return true;
        }
        self.route_interview(key);
        true
    }

    fn route_plan_surface(&mut self, key: KeyEvent) -> bool {
        match keymap::plain_char(key) {
            Some(':') => self.run_global(Command::Palette),
            Some('?') => self.run_global(Command::Help),
            Some('y') => self.run_global(Command::Copy),
            _ => {
                self.route_plan_view(key);
                true
            }
        }
    }

    fn route_history(&mut self, key: KeyEvent) -> bool {
        match keymap::plain_char(key) {
            Some(':') => return self.run_global(Command::Palette),
            Some('?') => return self.run_global(Command::Help),
            _ => {}
        }
        let Some(browser) = self.plan_history.as_mut() else {
            return true;
        };
        if let Some(reason) = browser.idle_reason(key) {
            self.notice = Some(format!("✗ {reason}"));
        }
        let was_loading = browser.loading;
        if !browser.key(key) {
            self.plan_history = None;
        } else if !was_loading && browser.loading {
            let offset = browser.offset;
            self.load_plan_history(offset);
        }
        true
    }

    fn route_config(&mut self, key: KeyEvent) -> bool {
        self.config_key(key);
        true
    }

    fn route_surface_key(&mut self, key: KeyEvent) -> bool {
        if self.route_workbench_navigation(key) || self.route_navigation_escape(key) {
            return true;
        }
        if keymap::plain_char(key) == Some('u')
            && self.navigation.screen == Screen::Workbench
            && self.graph_expanded.is_none()
            && self.details.is_some()
        {
            return self.details_key(key);
        }
        if self.embedded_diff_graph_active() {
            if embedded_diff_graph_key(key, self.graph_tab == 3) {
                return self.graph_key(key);
            }
            return self.diff_key(key);
        }
        if self.diff.is_some() {
            return self.diff_key(key);
        }
        if self.details.is_some() && self.graph_expanded.is_none() {
            return self.details_key(key);
        }
        self.navigation.background_focus == Focus::Graph && self.graph_key(key)
    }

    pub(in crate::lean::tui) fn run_global(&mut self, command: Command) -> bool {
        match command {
            Command::Palette => self.picker = Some(Picker::new(Kind::Commands)),
            Command::Help => self.show_help(self.help_here()),
            Command::Compose => {
                self.start_composer();
            }
            Command::ConversationDetails => {
                self.navigation.screen = Screen::Workbench;
                self.navigation.target = WorkbenchTarget::Session;
                self.navigation.focus = NavigationFocus::WorkbenchContent;
                self.open_details("conversation".into());
            }
            Command::Search => {
                self.navigation.screen = Screen::Workbench;
                self.navigation.target = WorkbenchTarget::Session;
                self.picker = Some(Picker::new(Kind::History));
            }
            Command::SearchHere => self.search_here(),
            Command::Copy => {
                if !self.selection_blocked() {
                    self.pending_clipboard = self.text_selection.text();
                    if self.pending_clipboard.is_none() {
                        self.notice = Some("✗ nothing is selected to copy".into());
                    }
                }
            }
            Command::Quit => return self.confirm_quit_if_unsent(),
            command => self.run_workflow(command),
        }
        true
    }

    fn search_here(&mut self) {
        if self.diff.is_some() || (self.details.is_some() && self.graph_expanded.is_none()) {
            self.notice = Some("✗ there is nothing to search on this view".into());
        } else if self.navigation.background_focus == Focus::Graph {
            self.picker = Some(Picker::new(Kind::Agents));
        } else {
            self.picker = Some(Picker::new(Kind::History));
        }
    }

    fn route_workbench_navigation(&mut self, key: KeyEvent) -> bool {
        if self.navigation.screen != Screen::Workbench || self.graph_expanded.is_some() {
            return false;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if !control && !alt {
            if let KeyCode::Char(digit @ '1'..='9') = key.code
                && !(self.navigation.target == WorkbenchTarget::Session
                    && self.navigation.presentation().tab == WorkbenchTab::Summary
                    && self.view.active_completion().is_some())
            {
                let key = self
                    .details
                    .as_ref()
                    .map_or("conversation", |details| details.key.as_str());
                let delivery = self
                    .details
                    .as_ref()
                    .and_then(|details| details.task_id())
                    .and_then(|id| self.view.tasks.iter().find(|task| task.id == id))
                    .is_some_and(|task| task.change_kind.has_delivery());
                if let Some(tab) = super::super::workbench::tabs_for(key, delivery)
                    .get((digit as u8 - b'1') as usize)
                    .copied()
                {
                    return self.workbench_select_tab(tab);
                }
            }
            if key.code == KeyCode::Char('t') {
                self.focus_native_terminal();
                return true;
            }
        }
        if self.navigation.focus == NavigationFocus::WorkbenchList
            && matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Enter)
        {
            if key.code == KeyCode::Enter {
                self.navigation.focus = NavigationFocus::WorkbenchContent;
                let compact = self.terminal_area.width < 90;
                self.navigation.update_presentation(|presentation| {
                    presentation.focus = NavigationFocus::WorkbenchContent;
                    if compact {
                        presentation.list_requested = false;
                    }
                });
                return true;
            }
            self.workbench_step_agent(key.code == KeyCode::Down);
            self.navigation.focus = NavigationFocus::WorkbenchList;
            self.navigation.update_presentation(|presentation| {
                presentation.focus = NavigationFocus::WorkbenchList;
                if self.terminal_area.width < 90 {
                    presentation.list_requested = true;
                }
            });
            return true;
        }
        if alt
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
            && self.navigation.presentation().tab == WorkbenchTab::Conversation
            && let Some(details) = self.details.as_mut()
            && details.visible_result_keys().len() > 1
        {
            details.change_result_document(if key.code == KeyCode::Right { 1 } else { -1 });
            self.schedule_output_document_fetch();
            return true;
        }
        if !control && !alt && key.code == KeyCode::Char('s') {
            self.navigation.update_presentation(|presentation| {
                presentation.split = !presentation.split;
                presentation.zoomed = false;
                if !presentation.split {
                    presentation.native_input = false;
                    presentation.focus = NavigationFocus::WorkbenchContent;
                }
            });
            if self.navigation.presentation().split {
                self.fetch_workbench_sessions();
            } else {
                self.navigation.focus = NavigationFocus::WorkbenchContent;
                if let Some(details) = &mut self.details {
                    details.native_focus = false;
                }
            }
            return true;
        }
        if !control && !alt && key.code == KeyCode::Char('P') {
            let current = match &self.navigation.target {
                WorkbenchTarget::Agent(_) => Some(self.workbench_terminal_owner()),
                WorkbenchTarget::Session => self
                    .details
                    .as_ref()
                    .filter(|details| details.key != "conversation")
                    .map(|details| details.composer_recipient(&details.key)),
            };
            if current.is_none()
                && !self
                    .navigation
                    .presentations
                    .values()
                    .any(|presentation| presentation.pinned)
            {
                self.notice = Some("✗ there is no terminal owner to pin".into());
                return true;
            }
            let mut unpinned = false;
            self.navigation.update_presentation(|presentation| {
                let pin =
                    current.filter(|role| presentation.terminal_owner.as_deref() != Some(role));
                unpinned = pin.is_none();
                presentation.terminal_owner = pin;
                presentation.pinned = presentation.terminal_owner.is_some();
                presentation.native_input = false;
            });
            if unpinned {
                for presentation in self.navigation.presentations.values_mut() {
                    presentation.terminal_owner = None;
                    presentation.pinned = false;
                }
            }
            self.fetch_workbench_sessions();
            return true;
        }
        if alt && matches!(key.code, KeyCode::Up | KeyCode::Down) && self.workbench_areas.split {
            self.navigation.update_presentation(|presentation| {
                let step = if key.code == KeyCode::Up {
                    -5_i16
                } else {
                    5_i16
                };
                presentation.terminal_percent =
                    (i16::from(presentation.terminal_percent) + step).clamp(10, 80) as u8;
            });
            return true;
        }
        if !control && !alt && key.code == KeyCode::Char('b') {
            let compact = self.terminal_area.width < 120;
            self.navigation.update_presentation(|presentation| {
                if compact {
                    presentation.list_requested = !presentation.list_requested;
                } else {
                    presentation.list_visible = !presentation.list_visible;
                }
            });
            if compact {
                self.navigation.focus = if self.navigation.presentation().list_requested {
                    NavigationFocus::WorkbenchList
                } else {
                    NavigationFocus::WorkbenchContent
                };
                let focus = self.navigation.focus;
                self.navigation
                    .update_presentation(|presentation| presentation.focus = focus);
            }
            return true;
        }
        if (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
        {
            return self.workbench_change_tab(if key.code == KeyCode::Right { 1 } else { -1 });
        }
        if !control && !alt && key.code == KeyCode::Char('W') {
            let work = crate::lean::tui::work_units::WorkUnits::new(&self.view);
            let Some(details) = self.details.as_ref() else {
                return false;
            };
            let Some(unit) = work.for_stage(&details.key) else {
                self.notice = Some("✗ no worker or reviewer to switch between".into());
                return true;
            };
            let at = unit
                .stages
                .iter()
                .position(|stage| stage.id.0 == details.key)
                .unwrap_or(0);
            let next = unit.stages[(at + 1) % unit.stages.len()].id.0.clone();
            self.open_details(next);
            return true;
        }
        if matches!(key.code, KeyCode::Char(',') | KeyCode::Char('.')) && !control && !alt {
            let direction = if key.code == KeyCode::Char('.') {
                1
            } else {
                -1
            };
            if let Some(details) = &mut self.details {
                self.result_fetch.cancel_document_fetch();
                details.change_round(&self.view, direction);
                self.navigation
                    .update_presentation(|presentation| presentation.native_input = false);
                self.navigation.update_presentation(|presentation| {
                    presentation.round = details.selected_round;
                });
                self.fetch_task();
                self.schedule_output_document_fetch();
                if details_without_rounds(self.details.as_ref()) {
                    self.notice = Some("✗ there is no other round to show".into());
                }
                return true;
            }
        }
        if (key.code == KeyCode::Tab || key.code == KeyCode::BackTab)
            && !(self.navigation.presentation().tab == WorkbenchTab::Diff
                && self.diff.is_some()
                && self.navigation.focus == NavigationFocus::WorkbenchContent)
        {
            let backwards = key.code == KeyCode::BackTab;
            let content_focus = if self.navigation.presentation().tab == WorkbenchTab::Pty {
                NavigationFocus::WorkbenchTerminal
            } else {
                NavigationFocus::WorkbenchContent
            };
            let panes = if self.workbench_areas.list_visible {
                vec![NavigationFocus::WorkbenchList, content_focus]
            } else {
                vec![content_focus]
            };
            let at = panes
                .iter()
                .position(|pane| *pane == self.navigation.focus)
                .unwrap_or(0);
            self.navigation.focus =
                panes[(at + if backwards { panes.len() - 1 } else { 1 }) % panes.len()];
            let focus = self.navigation.focus;
            self.navigation.update_presentation(|presentation| {
                presentation.focus = focus;
                if focus != NavigationFocus::WorkbenchList && self.terminal_area.width < 90 {
                    presentation.list_requested = false;
                }
            });
            if focus == NavigationFocus::WorkbenchTerminal {
                self.fetch_workbench_sessions();
            }
            if let Some(details) = &mut self.details {
                details.native_focus = self.navigation.presentation().native_input;
            }
            return true;
        }
        if !control && !alt && key.code == KeyCode::Char('z') {
            let zoomed = !self.navigation.presentation().zoomed;
            self.navigation.zoom(zoomed);
            if zoomed && self.navigation.focus == NavigationFocus::WorkbenchTerminal {
                self.navigation.focus = NavigationFocus::WorkbenchTerminal;
            }
            return true;
        }
        false
    }

    pub(in crate::lean::tui) fn workbench_step_agent(&mut self, down: bool) {
        let keys: Vec<String> = super::super::workbench::sidebar(&self.view)
            .into_iter()
            .filter(|row| row.stage)
            .map(|row| row.key)
            .collect();
        let Some(first) = keys.first() else {
            return;
        };
        let current = self.details.as_ref().map(|details| &details.key);
        let next = current
            .and_then(|key| keys.iter().position(|candidate| candidate == key))
            .map(|at| {
                if down {
                    (at + 1).min(keys.len() - 1)
                } else {
                    at.saturating_sub(1)
                }
            });
        let key = next.map_or(first, |index| &keys[index]);
        if current == Some(key) {
            return;
        }
        if self.navigation.focus == NavigationFocus::Composer
            && self.details.as_ref().is_some_and(|details| details.editing)
        {
            self.leave_composer();
        }
        let focus = self.navigation.focus;
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        if let Some(details) = &mut self.details {
            details.native_focus = false;
        }
        self.open_details(key.clone());
        let focus = if focus == NavigationFocus::WorkbenchTerminal
            && self.navigation.presentation().tab != WorkbenchTab::Pty
        {
            NavigationFocus::WorkbenchContent
        } else {
            focus
        };
        self.navigation.focus = focus;
        self.navigation.update_presentation(|presentation| {
            presentation.focus = focus;
            presentation.native_input = false;
        });
        if let Some(details) = &mut self.details {
            details.native_focus = false;
        }
    }

    fn workbench_change_tab(&mut self, direction: isize) -> bool {
        let Some(details) = &self.details else {
            return false;
        };
        let delivery = details
            .task_id()
            .and_then(|id| self.view.tasks.iter().find(|task| task.id == id))
            .is_some_and(|task| task.change_kind.has_delivery());
        let current = self.navigation.presentation().tab;
        let next =
            super::super::workbench::neighbour_tab(&details.key, delivery, current, direction);
        self.workbench_select_tab(next)
    }

    pub(in crate::lean::tui) fn workbench_select_tab(&mut self, next: WorkbenchTab) -> bool {
        let next = if self
            .details
            .as_ref()
            .is_some_and(|details| details.key.starts_with("reviewer:"))
            && next == WorkbenchTab::Checks
        {
            WorkbenchTab::Summary
        } else {
            next
        };
        self.navigation.focus = NavigationFocus::WorkbenchContent;
        self.navigation.update_presentation(|presentation| {
            presentation.focus = NavigationFocus::WorkbenchContent;
            presentation.native_input = false;
        });
        self.remember_workbench();
        if !self.workbench_areas.header.is_empty() && self.workbench_areas.content.is_empty() {
            self.navigation.focus = NavigationFocus::WorkbenchContent;
            self.navigation.update_presentation(|presentation| {
                presentation.focus = NavigationFocus::WorkbenchContent;
                presentation.list_requested = false;
            });
        }
        let current = self.navigation.presentation().tab;
        let Some(details) = &mut self.details else {
            return false;
        };
        self.navigation
            .update_presentation(|presentation| presentation.tab = next);
        details.prepare_workbench_details(Some(current), next);
        let details_key = details.key.clone();
        if next == WorkbenchTab::Diff {
            self.open_diff(&details_key);
        } else {
            self.diff = None;
        }
        if next == WorkbenchTab::Pty {
            self.fetch_workbench_sessions();
        }
        self.schedule_output_document_fetch();
        if next == WorkbenchTab::Conversation && details_key != "conversation" {
            self.fetch_task();
        }
        true
    }

    fn focus_native_terminal(&mut self) {
        self.workbench_select_tab(WorkbenchTab::Pty);
        self.navigation.focus = NavigationFocus::WorkbenchTerminal;
        self.navigation.update_presentation(|presentation| {
            presentation.focus = NavigationFocus::WorkbenchTerminal;
            presentation.native_input = true;
        });
        self.fetch_workbench_sessions();
        if let Some(details) = &mut self.details {
            details.native_focus = true;
        }
    }

    fn route_native_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(']') {
            if self.navigation.screen == Screen::Workbench {
                self.navigation
                    .update_presentation(|presentation| presentation.native_input = false);
            }
            if let Some(details) = &mut self.details {
                details.native_focus = false;
            }
            if self.navigation.background_focus == Focus::Graph && self.graph_tab == 1 {
                self.graph_tab = 0;
            }
        } else {
            self.native_send(crate::lean::terminal::Input::Key { event: key });
        }
    }

    fn route_flow_editor(&mut self, key: KeyEvent) {
        let Some(editor) = self.flow_editor.as_mut() else {
            return;
        };
        let task_id = editor.id_input.text.clone();
        let task_title = editor.title_input.text.clone();
        match editor.key(key, &self.view) {
            flow_editor::FlowEditorOutcome::None => {}
            flow_editor::FlowEditorOutcome::Close => self.flow_editor = None,
            flow_editor::FlowEditorOutcome::Submit {
                revision,
                request_ai_review,
            } => {
                self.send_flow_revision(*revision, request_ai_review, task_id, task_title);
            }
        }
    }

    fn route_graph_filters(&mut self, key: KeyEvent) {
        let Some(menu) = self.graph_filters.as_mut() else {
            return;
        };
        let providers = graph::providers(&self.view);
        let previous_scope = self.graph_scope.clone();
        let outcome = menu.key(key, &providers, &mut self.relations, &mut self.graph_scope);
        if self.graph_scope != previous_scope {
            self.graph_visibility_exception = None;
        }
        if outcome == graph_filters::Outcome::Close {
            self.graph_filters = None;
        }
    }

    fn route_unblock(&mut self, key: KeyEvent) {
        if let Some(modal) = self.recovery_consent.as_mut() {
            match modal.key(key) {
                consent::Outcome::None => {}
                consent::Outcome::Close => self.recovery_consent = None,
                consent::Outcome::Confirm => {
                    let consent = self.recovery_consent.take().expect("consent modal exists");
                    self.submit_recovery_consent(consent);
                }
            }
            return;
        }
        let Some(modal) = self.unblock.as_mut() else {
            return;
        };
        match modal.key(key) {
            unblock::Outcome::None => {}
            unblock::Outcome::Close => self.unblock = None,
            unblock::Outcome::Choose(choice) => {
                if let Some(state) = self.unblock.take() {
                    self.unblock_choice(state, choice);
                }
            }
        }
    }

    fn submit_recovery_consent(&self, consent: consent::RecoveryConsent) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.conversation.clone();
        std::thread::spawn(move || {
            let request = Request::Conversation(crate::lean::daemon::ConversationRequest::Recover(
                crate::lean::TaskRecoveryRequest {
                    conversation: conversation.clone(),
                    plan: consent.plan.clone(),
                    task: consent.task.clone(),
                    action: crate::lean::RecoveryAction::IntegrateWithConsent,
                    consent_files: Some(consent.selected_files()),
                    freshness_token: consent.token,
                    message: None,
                },
            ));
            let notice = match client.call(&request) {
                Ok(reply) => match reply["status"].as_str() {
                    Some(status) => format!(
                        "{}: {status} — {}",
                        consent.task,
                        reply["notice"].as_str().unwrap_or("recovery completed")
                    ),
                    None => format!("✗ recovery response has no final status: {reply}"),
                },
                Err(error) => format!("✗ {error}"),
            };
            let _ = updates.send(Update::Notice(notice));
        });
    }

    fn embedded_diff_graph_active(&self) -> bool {
        self.diff.is_some() && self.graph_expanded.is_some()
    }

    /// Alt+Up/Down scrolls the raw error the dock shows under a refused or
    /// uncertain action, before either arrow can move the raised option.
    fn scroll_completion_error(&mut self, key: KeyEvent) -> bool {
        key.modifiers == KeyModifiers::ALT
            && matches!(key.code, KeyCode::Up | KeyCode::Down)
            && self.completion_error_scroll.step(key.code == KeyCode::Down)
    }

    fn route_focused_decision(&mut self, key: KeyEvent) -> bool {
        if let Some(command) = passes_a_prompt(key) {
            return self.run_global(command);
        }
        if key.code == KeyCode::Esc {
            self.give_up_prompt_focus();
        } else {
            self.route_head_keys(key);
        }
        true
    }

    fn route_interview(&mut self, key: KeyEvent) {
        if !self.interview_visible() {
            return;
        }
        if let Some(form) = self
            .interview_forms
            .get_mut(&self.active_conversation_key())
        {
            let event = form.event;
            if key.code == KeyCode::Enter && key.kind != event::KeyEventKind::Press {
                return;
            }
            let answer = form.key(key);
            if key.code == KeyCode::Esc && self.prompt_focus == decision_queue::PromptFocus::Focused
            {
                self.prompt_focus = decision_queue::PromptFocus::Dismissed;
            }
            let selected = form.selected;
            self.raised_options.insert(
                (
                    self.active_conversation_key(),
                    decision_queue::QueueId::Question(event),
                ),
                selected,
            );
            if let Some(answer) = answer {
                self.send_interview_answer(answer);
            }
        }
    }

    fn route_plan_view(&mut self, key: KeyEvent) {
        let Some(plan) = self.plan_view.as_mut() else {
            return;
        };
        let action = plan.key(key, &self.view);
        self.handle_plan_action(action);
    }

    fn route_base_movement(&mut self, key: KeyEvent) -> bool {
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            if self.navigation.background_focus == Focus::Graph {
                self.cycle_work_stage(key.code == KeyCode::BackTab);
            } else {
                self.toggle_focus();
            }
            return true;
        }
        if self.navigation.background_focus == Focus::Chat {
            match key.code {
                KeyCode::Up => self.scroll += 1,
                KeyCode::Down => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::PageUp => self.scroll += 10,
                KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
                KeyCode::End => self.scroll = 0,
                _ => {}
            }
        }
        true
    }

    fn route_navigation_escape(&mut self, key: KeyEvent) -> bool {
        if key.code != KeyCode::Esc {
            return false;
        }
        if self.navigation.screen == Screen::Workbench
            && self.terminal_area.width < 90
            && self.navigation.presentation().list_requested
            && !self.native_input_blocked()
        {
            self.navigation.focus = NavigationFocus::WorkbenchContent;
            self.navigation.update_presentation(|presentation| {
                presentation.list_requested = false;
                presentation.focus = NavigationFocus::WorkbenchContent;
            });
            return true;
        }
        if self.navigation.presentation().zoomed {
            self.navigation.zoom(false);
            return true;
        }
        if self.navigation.screen == Screen::Workbench
            && self.details.is_none()
            && self.diff.is_none()
            && self.plan_view.is_none()
        {
            self.navigation.screen = Screen::Graph;
            self.set_focus(Focus::Graph);
            return true;
        }
        false
    }
}

fn passes_a_prompt(key: KeyEvent) -> Option<Command> {
    keymap::global(key)
        .map(|binding| binding.command)
        .filter(|command| {
            matches!(
                command,
                Command::Palette | Command::Help | Command::SwitchConversation | Command::Compose
            )
        })
}

fn details_without_rounds(details: Option<&Details>) -> bool {
    details.is_some_and(|details| details.available_rounds.len() < 2)
}

fn embedded_diff_graph_key(key: KeyEvent, allow_selection: bool) -> bool {
    matches!(
        key.code,
        KeyCode::Char('1'..='4' | ',' | '.') | KeyCode::Enter
    ) || (allow_selection && matches!(key.code, KeyCode::Left | KeyCode::Right))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use crate::lean::daemon::{Client, socket};
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    #[test]
    fn recovery_handler_loads_snapshot_and_submits_only_confirmed_files() {
        let directory = tempfile::tempdir().unwrap();
        let socket = socket(directory.path());
        let listener = UnixListener::bind(socket).unwrap();
        let (requests_tx, requests_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for response in [
                json!({"freshness_token":"pre-review-token"}),
                json!({"status":"needs_user","notice":"manual snapshot review ready"}),
                json!({
                    "status":"needs_user", "result":"snapshot-42", "round":3,
                    "verdict":{"approved":true,"result":"snapshot-42","round":3},
                    "base":"base-17", "freshness_token":"fresh-token-9",
                    "spec":{"delivery":"code"},
                    "feedback":{"manual_snapshot":{"result":"snapshot-42","round":3}}
                }),
                json!({"changed_files":["src/keep.rs","src/skip.rs"]}),
                json!({"status":"needs_user","notice":"one selected file integrated"}),
            ] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                requests_tx.send(request["request"].clone()).unwrap();
                let mut writer = stream;
                serde_json::to_writer(&mut writer, &json!({"data":response,"error":null})).unwrap();
                writer.write_all(b"\n").unwrap();
                writer.flush().unwrap();
            }
        });

        let client = Client::at(directory.path());
        let (mut app, updates) = App::test_app_with_client(client);
        app.view.apply(&json!({
            "seq":1,"kind":"plan_proposed",
            "payload":{"plan":"plan-7","tasks":[{"id":"task-4","title":"Manual fix","change_kind":"code","status":"failed"}]}
        }));
        app.view.apply(&json!({
            "seq":2,"kind":"task","payload":{"id":"task-4","status":"failed","reason":"worker exited"}
        }));
        app.open_unblock(Some("task-4".into()));
        assert!(
            app.unblock.as_ref().unwrap().choices.iter().any(|choice| {
                choice.action == crate::lean::RecoveryAction::ReviewManualSnapshot
            })
        );
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        for _ in 0..3 {
            app.route_unblock(key(KeyCode::Down));
        }
        app.route_unblock(key(KeyCode::Enter));
        let notice = updates
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        app.apply_update(notice);
        assert!(app.notice.as_deref().unwrap().contains("needs_user"));
        let task_request = requests_rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        assert_eq!(task_request["op"], "task");
        let review_request = requests_rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        assert_eq!(review_request["op"], "recover");
        assert_eq!(review_request["action"], "review_manual_snapshot");
        assert_eq!(review_request["freshness_token"], "pre-review-token");

        app.view.apply(&json!({
            "seq":3,"kind":"task","payload":{"id":"task-4","status":"needs_user"}
        }));
        app.open_unblock(Some("task-4".into()));
        assert!(
            app.unblock.as_ref().unwrap().choices.iter().any(|choice| {
                choice.action == crate::lean::RecoveryAction::IntegrateWithConsent
            })
        );
        app.route_unblock(key(KeyCode::Down));
        app.route_unblock(key(KeyCode::Enter));
        let conversation = app.active_conversation_key();
        let generation = app.generation;
        let Update::RecoveryConsent { result, .. } = updates
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap()
        else {
            panic!("recovery handler must return the loaded consent snapshot");
        };
        app.apply_update(Update::RecoveryConsent {
            conversation,
            generation,
            plan: "plan-7".into(),
            task: "task-4".into(),
            result,
        });
        let consent = app.recovery_consent.as_ref().unwrap();
        assert_eq!(consent.result, "snapshot-42");
        assert_eq!(consent.token, "fresh-token-9");
        assert_eq!(consent.target, "project working tree");

        app.route_unblock(key(KeyCode::Down));
        app.route_unblock(key(KeyCode::Char(' '))); // select only src/skip.rs
        app.route_unblock(key(KeyCode::Enter));
        assert!(app.recovery_consent.as_ref().unwrap().confirming);
        app.route_unblock(key(KeyCode::Enter));

        let task_request = requests_rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        assert_eq!(task_request["op"], "task");
        assert_eq!(task_request["id"], "task-4");
        assert_eq!(task_request["plan"], "plan-7");
        let diff_request = requests_rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        assert_eq!(diff_request["op"], "diff");
        let recover_request = requests_rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        assert_eq!(recover_request["op"], "recover");
        assert_eq!(recover_request["task"], "task-4");
        assert_eq!(recover_request["freshness_token"], "fresh-token-9");
        assert_eq!(recover_request["consent_files"], json!(["src/skip.rs"]));

        let notice = updates
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap();
        app.apply_update(notice);
        assert!(app.notice.as_deref().unwrap().contains("needs_user"));
        assert!(
            app.notice
                .as_deref()
                .unwrap()
                .contains("one selected file integrated")
        );
        server.join().unwrap();
    }
}
