use super::super::*;
mod click;
#[cfg(test)]
mod tests;
use super::super::input_owner::{InputKind, InputOwner};
use super::super::selection::DOUBLE_CLICK_WINDOW;
use super::jump_guard::Press;
use std::time::Instant;

impl App {
    pub(in crate::lean::tui) fn mouse_scroll(&mut self, down: bool) {
        if self.scroll_help(down) {
            return;
        }
        if self.picker.is_some() || self.editor.is_some() {
            return;
        }
        if self.interview_visible() {
            let active = self.active_conversation_key();
            if let Some(form) = self.interview_forms.get_mut(&active) {
                form.scroll_by(down, 3);
            }
            return;
        }
        if let Some(view) = &mut self.plan_view {
            view.key(
                event::KeyEvent::new(
                    if down { KeyCode::Down } else { KeyCode::Up },
                    KeyModifiers::NONE,
                ),
                &self.view,
            );
            return;
        } else if let Some(diff) = &mut self.diff {
            diff.key(if down { KeyCode::Down } else { KeyCode::Up });
            return;
        }
        if self.graph_expanded.is_none() && self.scroll_details(down) {
            return;
        }
        if self.navigation.background_focus == Focus::Graph {
            self.scroll_graph(down, false);
        } else {
            self.scroll_chat(down);
        }
    }

    fn scroll_help(&mut self, down: bool) -> bool {
        if self.help.is_none() {
            return false;
        }
        self.help_scroll = if down {
            (self.help_scroll + 3).min(self.help_max_scroll())
        } else {
            self.help_scroll.saturating_sub(3)
        };
        true
    }

    fn scroll_details(&mut self, down: bool) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        details.pending_g = false;
        if !down {
            details.follow = false;
        }
        details.scroll = if down {
            details.scroll.saturating_add(3)
        } else {
            details.scroll.saturating_sub(3)
        };
        true
    }

    /// Whether the pointer is over the graph while no overlay covers it.
    fn over_graph(&self, column: u16, row: u16) -> bool {
        self.help.is_none()
            && self.plan_view.is_none()
            && self.diff.is_none()
            && self.details.is_none()
            && self
                .graph_area
                .is_some_and(|area| area.contains(ratatui::layout::Position::new(column, row)))
    }

    fn scroll_graph(&mut self, down: bool, sideways: bool) {
        // The expanded card is part of the layout the view pans over.
        let graph = self.graph_for_key();
        self.pan_graph(&graph, down, if sideways { 6 } else { 3 }, sideways);
    }

    fn scroll_chat(&mut self, down: bool) {
        self.scroll = if down {
            self.scroll.saturating_sub(3)
        } else {
            self.scroll + 3
        };
    }

    fn press_hint(&mut self, code: KeyCode, modifiers: KeyModifiers, highlight_only: bool) {
        if !(highlight_only && self.hint_answers(code, modifiers)) {
            self.dispatch_key(event::KeyEvent::new(code, modifiers));
        }
    }

    pub fn mouse(&mut self, mouse: event::MouseEvent) -> bool {
        if mouse.kind != MouseEventKind::Moved {
            self.graph_follow.rest();
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .presence
                .area
                .contains((mouse.column, mouse.row).into())
        {
            self.close_report();
            return true;
        }
        let press = match mouse.kind {
            MouseEventKind::Down(_) => self.guard_press((mouse.column, mouse.row).into()),
            _ => Press::Normal,
        };
        if press == Press::Repeat
            || matches!(mouse.kind, MouseEventKind::Down(_))
                && self.repeats_spent_click((mouse.column, mouse.row).into())
        {
            return true;
        }
        let snapshot = |app: &Self| {
            (
                app.navigation.clone(),
                app.selected.clone(),
                app.details.as_ref().map(|details| details.key.clone()),
                app.open_layers(),
            )
        };
        let before = snapshot(self);
        let revision = self.navigation_revision;
        let result = self.mouse_inner(mouse, press == Press::HighlightOnly);
        if before != snapshot(self) && self.navigation_revision == revision {
            self.navigation_revision = self.navigation_revision.wrapping_add(1);
            self.cancel_superseded_attention_landing();
        }
        self.settle_attention_landing();
        result
    }

    /// The press that picked a picker item owns the left button until its
    /// release: neither a drag nor a repeated press may reach whatever the
    /// picker uncovered.
    fn consume_picker_gesture(&mut self, kind: MouseEventKind) -> bool {
        if !self.picker_release_pending {
            return false;
        }
        match kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left) => {
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.picker_release_pending = false;
                true
            }
            // Motion without a button means the release was never reported.
            MouseEventKind::Moved => {
                self.picker_release_pending = false;
                false
            }
            _ => false,
        }
    }

    fn is_rest_of_double_click(&self, mouse: event::MouseEvent) -> bool {
        mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self.spent_click.is_some_and(|(target, at)| {
                target.contains((mouse.column, mouse.row).into())
                    && at.elapsed() < DOUBLE_CLICK_WINDOW
            })
    }

    fn mouse_inner(&mut self, mouse: event::MouseEvent, highlight_only: bool) -> bool {
        if self.consume_picker_gesture(mouse.kind) {
            return true;
        }
        self.sync_interview();
        let owner = self.input_owner(InputKind::Mouse);
        if self.is_rest_of_double_click(mouse) {
            return true;
        }
        if owner == InputOwner::Confirm {
            self.workbench_dragging = false;
            return true;
        }
        if matches!(owner, InputOwner::Interview | InputOwner::Decision) {
            self.workbench_dragging = false;
        }
        let dock_uncovered = matches!(
            owner,
            InputOwner::Navigation
                | InputOwner::Composer
                | InputOwner::DetailsInput
                | InputOwner::Interview
                | InputOwner::Decision
        );
        let badge_shown = matches!(
            owner,
            InputOwner::Plan | InputOwner::History | InputOwner::Review
        );
        if (dock_uncovered || badge_shown)
            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((_, command)) = self
                .brand_actions
                .iter()
                .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
                .copied()
        {
            if command == Command::Attention && !self.attention_reachable() {
                return true;
            }
            self.run_workflow(command);
            return true;
        }
        if !dock_uncovered && self.handle_modal_mouse(mouse, highlight_only) {
            self.workbench_dragging = false;
            return true;
        }
        if matches!(owner, InputOwner::Navigation | InputOwner::Composer)
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
            && self
                .inspector_area
                .contains((mouse.column, mouse.row).into())
        {
            let down = mouse.kind == MouseEventKind::ScrollDown;
            if !self.inspector_messages.area.is_empty() {
                self.inspector_messages.scroll(down, 3);
            } else if down && self.inspector_preview_more {
                self.inspector_preview_offset += 1;
            } else if !down {
                self.inspector_preview_offset = self.inspector_preview_offset.saturating_sub(1);
            }
            return true;
        }
        if dock_uncovered
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
            && self
                .completion_error_scroll
                .area
                .contains((mouse.column, mouse.row).into())
            && self
                .completion_error_scroll
                .step(mouse.kind == MouseEventKind::ScrollDown)
        {
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && dock_uncovered
            && let Some((_, action)) = self
                .direction_choices
                .iter()
                .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
                .copied()
        {
            if let render::direction::Action::Answer(index)
            | render::direction::Action::Highlight(index) = action
                && self.click_focuses_offer(index)
            {
                return true;
            }
            match action {
                render::direction::Action::Answer(index) if !highlight_only => {
                    self.click_head_option(index)
                }
                render::direction::Action::Highlight(index)
                | render::direction::Action::Answer(index) => {
                    // A first click only raises the option, so nothing is sent
                    // until a click lands on the option the dock highlights.
                    if let Some(head) = self.selected_decision() {
                        let id = head.id.clone();
                        self.raise_head_option(&id, index);
                    }
                }
                render::direction::Action::Review => {
                    let active = self.active_conversation_key();
                    if let Some(form) = self.interview_forms.get_mut(&active) {
                        form.summon();
                    }
                }
                render::direction::Action::Plan => self.run_workflow(Command::Plan),
            }
            return true;
        }
        if (self.interview_visible()
            || self.direction_choices.iter().any(|(rect, action)| {
                matches!(action, render::direction::Action::Review)
                    && rect.contains((mouse.column, mouse.row).into())
            }))
            && dock_uncovered
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
        {
            let active = self.active_conversation_key();
            if let Some(form) = self.interview_forms.get_mut(&active) {
                form.scroll_by(mouse.kind == MouseEventKind::ScrollDown, 3);
            }
            return true;
        }
        // A click on the message field takes the keys back from the offer.
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && dock_uncovered
            && self.offer_holds_keys()
            && self
                .composer_opener
                .is_some_and(|area| area.contains((mouse.column, mouse.row).into()))
        {
            self.start_composer();
            return true;
        }
        if owner == InputOwner::Decision
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
        {
            let code = if mouse.kind == MouseEventKind::ScrollDown {
                KeyCode::Down
            } else {
                KeyCode::Up
            };
            return self.dispatch_key(event::KeyEvent::new(code, KeyModifiers::NONE));
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && dock_uncovered
            && (self.navigation.focus == NavigationFocus::Composer
                || owner == InputOwner::Decision
                || self.interview_visible()
                || self.details.as_ref().is_some_and(|details| details.editing))
            && let Some((target, code, modifiers)) = self
                .chrome_keys
                .iter()
                .find(|(rect, _, _)| {
                    rect.y == self.direction_area.bottom()
                        && rect.contains((mouse.column, mouse.row).into())
                })
                .copied()
        {
            let sends = self.send_request_id;
            self.press_hint(code, modifiers, highlight_only);
            if self.send_request_id != sends {
                self.spent_click = Some((target, Instant::now()));
            }
            return true;
        }
        if dock_uncovered
            && (self.navigation.focus == NavigationFocus::Composer
                || self.details.as_ref().is_some_and(|details| details.editing)
                || self.interview_visible())
        {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some((send, cancel)) = self.direction_actions
            {
                let position = (mouse.column, mouse.row).into();
                let held_back =
                    highlight_only && self.interview_visible() && send.contains(position);
                self.spent_click = [send, cancel]
                    .into_iter()
                    .find(|target| target.contains(position) && !held_back)
                    .map(|target| (target, Instant::now()));
                if send.contains(position) {
                    if self.interview_visible() {
                        self.press_hint(KeyCode::Enter, KeyModifiers::NONE, highlight_only);
                    } else if self.details.as_ref().is_some_and(|details| details.editing) {
                        self.submit_agent_message();
                    } else {
                        self.submit();
                    }
                } else if cancel.contains(position) {
                    self.dispatch_key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                }
            }
            return true;
        }
        if owner == InputOwner::Decision {
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && (!self.selection_blocked() || self.native_focused())
            && self
                .composer_opener
                .is_some_and(|area| area.contains((mouse.column, mouse.row).into()))
        {
            if self.native_focused() {
                self.leave_native_input();
            }
            self.start_composer();
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && (!self.selection_blocked() || self.native_focused())
            && let Some((_, code, modifiers)) = self
                .chrome_keys
                .iter()
                .find(|(area, _, _)| area.contains((mouse.column, mouse.row).into()))
                .copied()
        {
            if self.native_focused() {
                self.leave_native_input();
            }
            self.press_hint(code, modifiers, highlight_only);
            return true;
        }
        if self.handle_workbench_mouse(mouse) {
            return true;
        }
        if self.handle_native_mouse(mouse) {
            return true;
        }
        if !self.historical_diff_selected()
            && let Some(diff) = &mut self.diff
            && diff.file_pointer(mouse)
        {
            return true;
        }
        self.handle_content_mouse(mouse);
        true
    }

    fn leave_native_input(&mut self) {
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        self.navigation.focus = NavigationFocus::WorkbenchContent;
        if let Some(details) = &mut self.details {
            details.native_focus = false;
        }
    }

    fn handle_workbench_mouse(&mut self, mouse: event::MouseEvent) -> bool {
        if self.navigation.screen != Screen::Workbench {
            return false;
        }
        if !matches!(
            self.input_owner(InputKind::Mouse),
            InputOwner::Navigation | InputOwner::Composer | InputOwner::DetailsInput
        ) {
            self.workbench_dragging = false;
            return false;
        }
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) && self.workbench_areas.list_visible
            && self
                .workbench_areas
                .list
                .contains((mouse.column, mouse.row).into())
        {
            self.workbench_step_agent(mouse.kind == MouseEventKind::ScrollDown);
            return true;
        }
        if self.workbench_dragging {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    let mut presentation = self.navigation.presentation();
                    if super::super::workbench::resize_areas(
                        self.workbench_areas,
                        &mut presentation,
                        mouse.row,
                    ) {
                        self.navigation.update_presentation(|current| {
                            current.terminal_percent = presentation.terminal_percent;
                        });
                    }
                    return true;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.workbench_dragging = false;
                    return true;
                }
                _ => return true,
            }
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((_, tab)) = self
                .workbench_tabs
                .iter()
                .find(|(area, _)| area.contains((mouse.column, mouse.row).into()))
                .copied()
        {
            self.focus_workbench_content();
            self.workbench_select_tab(tab);
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .workbench_areas
                .separator
                .contains((mouse.column, mouse.row).into())
        {
            self.workbench_dragging = true;
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .workbench_areas
                .terminal
                .contains((mouse.column, mouse.row).into())
        {
            self.navigation.focus = NavigationFocus::WorkbenchTerminal;
            self.navigation.update_presentation(|presentation| {
                presentation.focus = NavigationFocus::WorkbenchTerminal;
                presentation.native_input = true;
            });
            self.fetch_workbench_sessions();
            if let Some(details) = &mut self.details {
                details.native_focus = true;
            }
            return false;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .workbench_areas
                .content
                .contains((mouse.column, mouse.row).into())
        {
            self.focus_workbench_content();
            if let Some(details) = &mut self.details
                && details.on_tab(WorkbenchTab::Conversation)
                && details.text_area.contains((mouse.column, mouse.row).into())
            {
                let offset = usize::from(mouse.row - details.text_area.y);
                details.selected_conversation_comment = details
                    .conversation_comments
                    .iter()
                    .find(|(rows, _)| rows.contains(&offset))
                    .map(|(_, id)| *id);
            }
            return false;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self.workbench_areas.list_visible
            && self
                .workbench_areas
                .list
                .contains((mouse.column, mouse.row).into())
        {
            let rows = super::super::workbench::sidebar(&self.view);
            let row = mouse.row.saturating_sub(self.workbench_areas.list.y) as usize
                + super::super::workbench::visible_start(
                    &rows,
                    &self.navigation.target,
                    self.workbench_areas.list.height,
                );
            if let Some(row) = rows.get(row) {
                self.focus_workbench_content();
                self.open_work_card_or_stage(row);
                self.focus_workbench_content();
                let focus = if self.terminal_area.width < 90 {
                    NavigationFocus::WorkbenchContent
                } else {
                    NavigationFocus::WorkbenchList
                };
                self.navigation.focus = focus;
                self.navigation.update_presentation(|presentation| {
                    presentation.focus = focus;
                    if self.terminal_area.width < 90 {
                        presentation.list_requested = false;
                    }
                });
            }
            return true;
        }
        false
    }

    fn focus_workbench_content(&mut self) {
        self.navigation.focus = NavigationFocus::WorkbenchContent;
        self.navigation.update_presentation(|presentation| {
            presentation.focus = NavigationFocus::WorkbenchContent;
            presentation.native_input = false;
        });
        if let Some(details) = &mut self.details {
            details.native_focus = false;
        }
    }

    fn handle_content_mouse(&mut self, mouse: event::MouseEvent) {
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((_, action)) = self
                .inspector_hits
                .iter()
                .find(|(area, _)| area.contains((mouse.column, mouse.row).into()))
                .cloned()
        {
            self.activate_inspector(action);
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self
                .now_area
                .is_some_and(|area| area.contains((mouse.column, mouse.row).into()))
        {
            self.mouse_click(mouse.column, mouse.row);
            return;
        }
        self.update_selection_context();
        if !self.selection_blocked() {
            self.text_selection.mouse(mouse);
        }
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self
                    .graph_card_area
                    .is_some_and(|area| area.contains((mouse.column, mouse.row).into())) =>
            {
                // The wheel over an expanded card scrolls what it shows.
                self.scroll_expanded_card(if mouse.kind == MouseEventKind::ScrollDown {
                    -3
                } else {
                    3
                });
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self.over_graph(mouse.column, mouse.row) =>
            {
                let sideways = mouse.modifiers.contains(KeyModifiers::SHIFT);
                self.scroll_graph(mouse.kind == MouseEventKind::ScrollDown, sideways);
            }
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight
                if self.over_graph(mouse.column, mouse.row) =>
            {
                self.scroll_graph(mouse.kind == MouseEventKind::ScrollRight, true);
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self.help.is_none()
                    && self.picker.is_none()
                    && self.editor.is_none()
                    && !self.interview_visible()
                    && self.plan_view.is_some() =>
            {
                if let Some(view) = &mut self.plan_view {
                    view.mouse_scroll(
                        mouse.column,
                        mouse.row,
                        mouse.kind == MouseEventKind::ScrollDown,
                        &self.view,
                    );
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.mouse_scroll(mouse.kind == MouseEventKind::ScrollDown);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.mouse_click(mouse.column, mouse.row);
            }
            MouseEventKind::Down(MouseButton::Right)
                if self.over_graph(mouse.column, mouse.row) =>
            {
                self.open_menu_at(mouse.column, mouse.row);
            }
            _ => {}
        }
    }

    fn handle_native_mouse(&mut self, mut mouse: event::MouseEvent) -> bool {
        if !self.native_focused() {
            return false;
        }
        if let Some(details) = &self.details {
            let area = details.native_areas[details.active_panel];
            if area.contains((mouse.column, mouse.row).into()) {
                mouse.column -= area.x;
                mouse.row -= area.y;
                self.native_send(crate::lean::terminal::Input::Mouse { event: mouse });
            }
        }
        true
    }

    fn handle_modal_mouse(&mut self, mouse: event::MouseEvent, highlight_only: bool) -> bool {
        self.update_selection_context();
        match self.input_owner(InputKind::Mouse) {
            InputOwner::Attention => self.attention_mouse(mouse),
            InputOwner::Filters => self.click_graph_filters(mouse),
            InputOwner::AgentMenu => self.click_agent_menu(mouse),
            InputOwner::Recovery => self.click_unblock(mouse, highlight_only),
            InputOwner::Help | InputOwner::Interview => self.wheel_over_modal(mouse.kind),
            InputOwner::Picker => self.picker_mouse(mouse),
            InputOwner::Review => self.review_mouse(mouse),
            InputOwner::Confirm
            | InputOwner::History
            | InputOwner::Config
            | InputOwner::Flow
            | InputOwner::Consent
            | InputOwner::Editor => {}
            InputOwner::Plan
            | InputOwner::Decision
            | InputOwner::Composer
            | InputOwner::DetailsInput
            | InputOwner::Navigation => return false,
        }
        true
    }

    fn wheel_over_modal(&mut self, kind: MouseEventKind) {
        if matches!(kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown) {
            self.mouse_scroll(kind == MouseEventKind::ScrollDown);
        }
    }

    fn update_selection_context(&mut self) {
        if self.selection_blocked() {
            self.text_selection = Default::default();
        }
        self.text_selection
            .invalidate_context(&self.selection_context());
    }

    fn click_graph_filters(&mut self, mouse: event::MouseEvent) {
        if self.select_held_filter(mouse) {
            return;
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let providers = graph::providers(&self.view);
        let Some(menu) = self.graph_filters.as_mut() else {
            return;
        };
        let previous_scope = self.graph_scope.clone();
        let outcome = menu.click(
            mouse.column,
            mouse.row,
            &providers,
            &mut self.relations,
            &mut self.graph_scope,
        );
        if self.graph_scope != previous_scope {
            self.graph_visibility_exception = None;
        }
        if outcome == graph_filters::Outcome::Close {
            self.graph_filters = None;
        }
    }

    fn select_held_filter(&mut self, mouse: event::MouseEvent) -> bool {
        if !self.is_held(InputOwner::Filters) {
            return false;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some(menu) = self.graph_filters.as_mut()
            && menu.select_at(mouse.column, mouse.row)
        {
            self.release_hold(InputOwner::Filters);
        }
        true
    }

    fn click_unblock(&mut self, mouse: event::MouseEvent, highlight_only: bool) {
        if let MouseEventKind::ScrollUp | MouseEventKind::ScrollDown = mouse.kind
            && let Some(modal) = self.unblock.as_mut()
        {
            modal.wheel(mouse.kind == MouseEventKind::ScrollDown);
            return;
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let outcome = self
            .unblock
            .as_mut()
            .map(|modal| modal.click(mouse.column, mouse.row));
        let held = self.is_held(InputOwner::Recovery);
        if matches!(outcome, Some(unblock::Outcome::Choose(_))) {
            self.release_hold(InputOwner::Recovery);
        }
        if let Some(unblock::Outcome::Choose(choice)) = outcome
            && !highlight_only
            && !held
            && let Some(state) = self.unblock.take()
        {
            self.unblock_choice(state, choice);
        }
    }
}
