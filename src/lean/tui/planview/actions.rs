use super::*;
use std::mem;

#[derive(Clone, Copy)]
struct KeyState {
    max_cursor: usize,
    decidable: bool,
    acceptable: bool,
    drafts: usize,
}

impl PlanView {
    /// Handle keyboard navigation and actions in the full-screen plan view.
    pub fn key(&mut self, key: KeyEvent, view: &View) -> PlanAction {
        let lines = self.description_lines(view);
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return PlanAction::None;
        }
        let second_g = mem::replace(&mut self.pending_g, false);
        if key.code == KeyCode::Char('g') {
            if second_g {
                if self.graph_focused {
                    self.graph_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), view);
                } else {
                    self.cursor = 0;
                }
            } else {
                self.pending_g = true;
            }
            return PlanAction::None;
        }
        if key.code == KeyCode::Char('b') && key.modifiers.is_empty() {
            if view.tasks.is_empty() {
                return PlanAction::Unavailable("there is no task graph to show");
            }
            self.graph_focused = !self.graph_focused;
            self.graph_reveal = true;
            return PlanAction::None;
        }
        if self.graph_focused && self.graph_key(key, view) {
            return PlanAction::None;
        }
        let state = self.prepare_key(view, lines.len());
        self.regular_action(key.code, view, &lines, state)
    }

    fn prepare_key(&mut self, view: &View, line_count: usize) -> KeyState {
        let max_cursor = line_count.saturating_sub(1);
        self.cursor = self.cursor.min(max_cursor);
        let mut state = self.action_state(view);
        state.max_cursor = max_cursor;
        state
    }

    fn action_state(&mut self, view: &View) -> KeyState {
        KeyState {
            max_cursor: self.cursor,
            decidable: view.plan_proposed(),
            acceptable: view.plan_proposed() && view.open_plan_comments().is_empty(),
            drafts: view.draft_plan_comments().len(),
        }
    }

    fn regular_action(
        &mut self,
        code: KeyCode,
        view: &View,
        lines: &[DocLine],
        state: KeyState,
    ) -> PlanAction {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => PlanAction::Close,
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(self.cursor.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_cursor((self.cursor + 1).min(state.max_cursor))
            }
            KeyCode::PageUp => self.move_cursor(self.cursor.saturating_sub(10)),
            KeyCode::PageDown => self.move_cursor((self.cursor + 10).min(state.max_cursor)),
            KeyCode::Home => self.move_cursor(0),
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(state.max_cursor),
            KeyCode::Tab | KeyCode::Right => self.move_button(true),
            KeyCode::BackTab | KeyCode::Left => self.move_button(false),
            KeyCode::Char('a' | '1') if state.acceptable => PlanAction::Accept,
            KeyCode::Char('x' | '2') if state.decidable => PlanAction::Reject,
            KeyCode::Char('W' | '3') => PlanAction::CommentWholePlan,
            KeyCode::Char('a') => PlanAction::Unavailable(if state.decidable {
                "send the draft comments (Review) and resolve the rest first"
            } else {
                "there is no plan to accept"
            }),
            KeyCode::Char('x') => PlanAction::Unavailable("there is no plan to reject"),
            KeyCode::Char('V') if state.drafts == 0 => {
                PlanAction::Unavailable("there are no draft comments to send")
            }
            KeyCode::Char('V' | '4') => self.activate(BottomButton::Review, state),
            KeyCode::Char('M' | '5') => PlanAction::OpenRegimePicker,
            KeyCode::Char('D') | KeyCode::Backspace => self.remove_selected_task(view, lines),
            KeyCode::Char('c') if self.graph_focused => self
                .selected_line_number(view)
                .and_then(|number| {
                    self.build_lines(view)
                        .into_iter()
                        .find(|line| line.number == number)
                })
                .map_or(PlanAction::CommentWholePlan, |line| {
                    PlanAction::CommentLine {
                        line: line.number,
                        text_preview: line.text,
                    }
                }),
            KeyCode::Char('c') => line_comment(self.cursor, lines),
            KeyCode::Delete | KeyCode::Char('d') => self.delete_comment(view).or_say(code),
            KeyCode::Char('r') => self.toggle_comment(view).or_say(code),
            KeyCode::Enter => self.activate(self.button, state),
            _ => PlanAction::None,
        }
    }

    fn move_cursor(&mut self, cursor: usize) -> PlanAction {
        self.cursor = cursor;
        PlanAction::None
    }

    fn move_button(&mut self, next: bool) -> PlanAction {
        self.button = if next {
            self.button.next()
        } else {
            self.button.prev()
        };
        PlanAction::None
    }

    fn remove_selected_task(&self, view: &View, lines: &[DocLine]) -> PlanAction {
        let task_id = if self.graph_focused {
            view.tasks.get(self.graph_selected).map(|t| t.id.clone())
        } else {
            lines
                .get(self.cursor)
                .and_then(|line| line.task_id.clone())
                .or_else(|| view.tasks.get(self.graph_selected).map(|t| t.id.clone()))
        };
        task_id.map_or(
            PlanAction::Unavailable("there is no task to retire"),
            PlanAction::RemoveTask,
        )
    }

    fn selected_comments<'a>(&self, view: &'a View) -> Vec<&'a Comment> {
        if self.graph_focused {
            let Some(task) = view.tasks.get(self.graph_selected) else {
                return Vec::new();
            };
            self.build_lines(view)
                .iter()
                .filter(|line| line.task_id.as_deref() == Some(&task.id))
                .flat_map(|line| self.line_comments(view, line.number))
                .collect()
        } else {
            self.line_comments(view, self.selected_line_number(view).unwrap_or(0))
        }
    }

    fn delete_comment(&self, view: &View) -> PlanAction {
        self.selected_comments(view)
            .into_iter()
            .rev()
            .find(|comment| comment.status == "draft")
            .or_else(|| self.selected_comments(view).into_iter().next_back())
            .or_else(|| {
                (!self.graph_focused)
                    .then(|| {
                        self.whole_plan_comments(view)
                            .into_iter()
                            .rev()
                            .find(|comment| comment.status == "draft")
                            .or_else(|| whole_plan_comment(self, view))
                    })
                    .flatten()
            })
            .map(|comment| PlanAction::ToggleResolveComment {
                id: comment.id,
                next_status: "deleted".into(),
            })
            .unwrap_or(PlanAction::None)
    }

    fn toggle_comment(&self, view: &View) -> PlanAction {
        let comment = self
            .selected_comments(view)
            .into_iter()
            .find(|comment| comment.status == "open")
            .or_else(|| self.selected_comments(view).into_iter().next())
            .or_else(|| {
                (self.cursor == 0 && !self.graph_focused)
                    .then(|| whole_plan_comment(self, view))
                    .flatten()
            });
        comment.map_or(PlanAction::None, |comment| {
            let next_status = if comment.status == "open" {
                "resolved".to_owned()
            } else {
                "open".to_owned()
            };
            PlanAction::ToggleResolveComment {
                id: comment.id,
                next_status,
            }
        })
    }

    /// Activate a comment, review or rejection action.
    fn activate(&mut self, button: BottomButton, state: KeyState) -> PlanAction {
        match button {
            BottomButton::Review if state.drafts > 0 => PlanAction::SubmitReview,
            BottomButton::Review => PlanAction::None,
            BottomButton::Accept if state.acceptable => PlanAction::Accept,
            BottomButton::Accept => PlanAction::None,
            BottomButton::Reject if state.decidable => PlanAction::Reject,
            BottomButton::Reject => PlanAction::None,
            BottomButton::CommentWholePlan => PlanAction::CommentWholePlan,
            BottomButton::Regime => PlanAction::OpenRegimePicker,
        }
    }

    /// Handle mouse wheel scroll at `(col, row)`, targeting only the hovered pane.
    pub fn mouse_scroll(&mut self, col: u16, row: u16, down: bool, view: &View) {
        let pos = ratatui::layout::Position::new(col, row);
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

    /// Handle mouse click at `(col, row)`.
    pub fn mouse_click(&mut self, col: u16, row: u16, view: &View) -> PlanAction {
        let state = self.action_state(view);
        if let Some(action) = self.click_button(col, row, state) {
            return action;
        }
        let pos = ratatui::layout::Position::new(col, row);
        if self.regime_rect.contains(pos) {
            self.button = BottomButton::Regime;
            return PlanAction::OpenRegimePicker;
        }
        if self.task_area.contains(pos) {
            self.graph_focused = true;
            if let Some((_, index)) = self.task_rects.iter().find(|(rect, _)| rect.contains(pos)) {
                self.graph_selected = *index;
                self.task_scroll = 0;
                self.graph_reveal = true;
            }
            return PlanAction::None;
        }
        self.click_document(col, row, view);
        PlanAction::None
    }

    fn click_button(&mut self, col: u16, row: u16, state: KeyState) -> Option<PlanAction> {
        let pos = ratatui::layout::Position::new(col, row);
        let buttons = [
            BottomButton::Accept,
            BottomButton::Reject,
            BottomButton::CommentWholePlan,
            BottomButton::Review,
            BottomButton::Regime,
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
        let pos = ratatui::layout::Position::new(col, row);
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

impl PlanAction {
    fn or_say(self, code: KeyCode) -> Self {
        match (self, code) {
            (Self::None, KeyCode::Char(_)) => Self::Unavailable("there is no comment on this line"),
            (action, _) => action,
        }
    }
}

fn line_comment(cursor: usize, lines: &[DocLine]) -> PlanAction {
    if lines.is_empty() {
        return PlanAction::CommentWholePlan;
    }
    let preview = lines
        .get(cursor)
        .map(|line| line.text.clone())
        .unwrap_or_default();
    PlanAction::CommentLine {
        line: lines.get(cursor).map_or(1, |line| line.number),
        text_preview: preview,
    }
}

fn whole_plan_comment<'a>(plan: &PlanView, view: &'a View) -> Option<&'a Comment> {
    plan.whole_plan_comments(view)
        .into_iter()
        .find(|comment| comment.status == "open")
        .or_else(|| plan.whole_plan_comments(view).into_iter().next())
}
