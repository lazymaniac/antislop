//! Clicks and wheel scrolling in the plan view.

use super::*;
use ratatui::layout::Position;

impl PlanView {
    /// Handle mouse wheel scroll at `(col, row)`, targeting only the hovered pane.
    pub fn mouse_scroll(&mut self, col: u16, row: u16, down: bool, view: &View) {
        let pos = Position::new(col, row);
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        if self.task_area.contains(pos) && !view.tasks.is_empty() {
            self.graph_focused = true;
            let _ = self.graph_key(KeyEvent::new(code, KeyModifiers::NONE), view);
            return;
        }
        if self.doc_area.contains(pos) {
            self.graph_focused = false;
            let max_cursor = self.description_lines(view).len().saturating_sub(1);
            self.cursor = if down {
                (self.cursor + 1).min(max_cursor)
            } else {
                self.cursor.saturating_sub(1)
            };
            return;
        }
        self.key(KeyEvent::new(code, KeyModifiers::NONE), view);
    }

    /// The task drawn at `(col, row)`.
    pub(in crate::lean::tui) fn task_at(&self, col: u16, row: u16) -> Option<usize> {
        let pos = Position::new(col, row);
        let mut tasks = self.task_rects.iter();
        let (_, index) = tasks.find(|(rect, _)| rect.contains(pos))?;
        Some(*index)
    }

    /// Whether a click at `(col, row)` picks a button, a task or a line.
    pub(in crate::lean::tui) fn selects_at(&self, col: u16, row: u16) -> bool {
        let pos = Position::new(col, row);
        self.button_rects
            .iter()
            .chain([&self.agents_rect, &self.menu_rect])
            .chain(self.task_rects.iter().map(|(rect, _)| rect))
            .any(|rect| rect.contains(pos))
            || self.doc_area.contains(pos)
                && self
                    .row_docs
                    .get(self.scroll + usize::from(row - self.doc_area.y))
                    .is_some_and(Option::is_some)
    }

    /// Handle mouse click at `(col, row)`.
    pub fn mouse_click(&mut self, col: u16, row: u16, view: &View) -> PlanAction {
        let state = self.action_state(view);
        if let Some(action) = self.click_button(col, row, state) {
            return action;
        }
        let pos = Position::new(col, row);
        if self.agents_rect.contains(pos) {
            self.button = BottomButton::Agents;
            return PlanAction::ChooseAgents;
        }
        if self.menu_rect.contains(pos) {
            self.graph_focused = true;
            return self.of_task(view, PlanAction::TaskMenu);
        }
        if self.task_area.contains(pos) {
            let selected = self.graph_focused.then_some(self.graph_selected);
            self.graph_focused = true;
            let Some(index) = self.task_at(col, row) else {
                return PlanAction::None;
            };
            self.graph_selected = index;
            self.graph_reveal = true;
            // The second tap on a task asks what can be done with it.
            if selected == Some(index) {
                return PlanAction::TaskMenu;
            }
            self.task_scroll = 0;
            return PlanAction::None;
        }
        self.click_document(col, row, view);
        PlanAction::None
    }

    fn click_button(&mut self, col: u16, row: u16, state: KeyState) -> Option<PlanAction> {
        let pos = Position::new(col, row);
        let buttons = [
            BottomButton::Accept,
            BottomButton::Reject,
            BottomButton::CommentWholePlan,
            BottomButton::Review,
            BottomButton::Agents,
        ];
        for (rect, button) in self.button_rects.into_iter().zip(buttons) {
            if rect.contains(pos) {
                self.button = button;
                return Some(self.activate(button, state));
            }
        }
        None
    }

    fn click_document(&mut self, col: u16, row: u16, view: &View) {
        let pos = Position::new(col, row);
        if !self.doc_area.contains(pos) {
            return;
        }
        self.graph_focused = false;
        let rel_y = usize::from(row.saturating_sub(self.doc_area.y));
        if let Some(Some(idx)) = self.row_docs.get(self.scroll + rel_y) {
            self.cursor = (*idx).min(self.description_lines(view).len().saturating_sub(1));
        }
    }
}
