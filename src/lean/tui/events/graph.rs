use super::super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    pub(in crate::lean::tui) fn graph_key(&mut self, key: KeyEvent) -> bool {
        self.selected = graph::card_key(&self.view, &self.selected);
        if self.graph_expanded.is_some()
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Char(',' | '.'))
        {
            let before = self
                .details
                .as_ref()
                .and_then(|details| details.selected_round);
            if let Some(details) = &mut self.details {
                details.change_round(
                    &self.view,
                    if key.code == KeyCode::Char(',') {
                        -1
                    } else {
                        1
                    },
                );
            }
            if self
                .details
                .as_ref()
                .and_then(|details| details.selected_round)
                != before
            {
                self.fetch_task();
                if self.graph_tab == 2 {
                    self.open_graph_diff();
                }
            }
            return true;
        }
        if self.expanded_card_key(key) {
            return true;
        }
        if self
            .selected_work_stage()
            .as_deref()
            .is_some_and(|key| self.inspector_messages.matches(&self.conversation, key))
            && self.inspector_messages.key(key)
        {
            return true;
        }
        let graph = self.graph_for_key();
        if let Some(handled) = self.graph_scroll_key(key, &graph) {
            return handled;
        }
        if let Some((dx, dy)) = graph_direction(key.code) {
            self.move_graph_selection(&graph, dx, dy);
            return true;
        }
        self.graph_action_key(key)
    }

    /// An expanded card keeps the selection: ←/→ switch its tabs, and the
    /// arrows and page keys scroll the open tab's content.
    fn expanded_card_key(&mut self, key: KeyEvent) -> bool {
        if self.graph_expanded.is_none() || key.modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Left | KeyCode::Right if !control => {
                let count = self.graph_tab_count();
                let next = if key.code == KeyCode::Left {
                    (self.graph_tab + count - 1) % count
                } else {
                    (self.graph_tab + 1) % count
                };
                self.set_graph_tab(next);
                return true;
            }
            _ => {}
        }
        let height = i32::from(self.graph_card_area.map_or(10, |area| area.height.max(2)));
        let lines = match key.code {
            KeyCode::Up => 1,
            KeyCode::Down => -1,
            KeyCode::PageUp => height - 1,
            KeyCode::PageDown => 1 - height,
            KeyCode::Char('u') if control => height / 2,
            KeyCode::Char('d') if control => -(height / 2),
            _ => return false,
        };
        self.scroll_expanded_card(lines);
        true
    }

    /// Scrolls the open tab of the expanded card: positive `lines` go back
    /// towards the top.
    pub(in crate::lean::tui) fn scroll_expanded_card(&mut self, lines: i32) {
        match self.graph_tab {
            1 => {
                self.graph_card_scroll =
                    (self.graph_card_scroll as i64 - i64::from(lines)).max(0) as usize;
            }
            0 => {
                if let Some(details) = &mut self.details {
                    details.dash_scroll(-(lines as isize));
                }
            }
            2 => {
                if let Some(diff) = &mut self.diff {
                    let code = if lines > 0 {
                        KeyCode::Up
                    } else {
                        KeyCode::Down
                    };
                    for _ in 0..lines.unsigned_abs() {
                        diff.key(code);
                    }
                }
            }
            _ => {}
        }
    }

    /// The expanded card's tabs; a Diff opened with `4` or `d` counts too.
    fn graph_tab_count(&self) -> usize {
        self.graph_expanded
            .as_deref()
            .map_or(1, |key| graph::expanded_tab_names(&self.view, key).len())
            .max(self.graph_tab + 1)
    }

    fn set_graph_tab(&mut self, tab: usize) {
        self.graph_tab = tab;
        self.graph_card_scroll = 0;
        if let Some(details) = &mut self.details {
            details.native_focus = false;
            details.dash_scroll = 0;
        }
        if tab == 2 {
            self.open_graph_diff();
        } else {
            // The diff takes keys while it is open: close it with its tab.
            self.diff = None;
        }
    }

    pub(in crate::lean::tui) fn graph_for_key(&self) -> Graph {
        Graph::new_with_expanded(
            &self.view,
            &self.graph_scope_with_exception(),
            &self.graph_collapsed,
            self.graph_grouping,
            self.graph_viewport,
            self.graph_expanded.clone(),
            self.graph_tab,
        )
    }

    fn graph_scroll_key(&mut self, key: KeyEvent, graph: &Graph) -> Option<bool> {
        let down = match key.code {
            KeyCode::PageDown => Some(true),
            KeyCode::PageUp => Some(false),
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(true),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(false),
            _ => None,
        }?;
        let height = self.graph_viewport.map_or(10, |(_, height)| height);
        let amount = if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            height.saturating_sub(2).max(1)
        } else {
            (height / 2).max(1)
        };
        self.pan_graph(graph, down, amount, false);
        Some(true)
    }

    fn move_graph_selection(&mut self, graph: &Graph, dx: i32, dy: i32) {
        if !graph.node(&self.selected).is_some_and(|node| node.visible) {
            self.select_visible_graph_node(graph);
        } else if let Some(next) = graph.neighbour(&self.selected, dx, dy) {
            self.select_node(next);
        }
    }

    fn select_visible_graph_node(&mut self, graph: &Graph) {
        let worker = self
            .selected
            .split_once(':')
            .map(|(_, id)| format!("worker:{id}"));
        let selected = worker
            .and_then(|key| visible_graph_key(graph, &key))
            .or_else(|| visible_graph_key(graph, ORCHESTRATOR))
            .or_else(|| {
                graph
                    .nodes
                    .iter()
                    .find(|node| node.visible)
                    .map(|node| node.key.clone())
            })
            .unwrap_or_else(|| ORCHESTRATOR.into());
        self.select_node(selected);
    }

    fn graph_action_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('b') {
            if self.terminal_area.width < 120 {
                self.navigation.compact_secondary = !self.navigation.compact_secondary;
            } else {
                self.graph_inspector_visible = !self.graph_inspector_visible;
            }
            return true;
        }
        match key.code {
            KeyCode::Esc => {
                if self.graph_link_source.take().is_some() {
                    self.notice = Some("Dependency linking cancelled".into());
                } else {
                    self.navigation.work_selection = None;
                    self.navigation.compact_secondary = false;
                }
            }
            KeyCode::Char('q') => return self.confirm_quit_if_unsent(),
            KeyCode::Char('?') => self.show_help(Help::Graph),
            KeyCode::Char('/') => self.picker = Some(Picker::new(Kind::Agents)),
            KeyCode::Char('p') => self.run_workflow(Command::Plan),
            KeyCode::Char('u') => self.open_unblock(
                if self.selected == ORCHESTRATOR && self.view.audit_retryable() {
                    None
                } else {
                    self.selected_work_stage()
                },
            ),
            KeyCode::Char('t')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(key) = self.selected_work_stage() {
                    self.activate_inspector(crate::lean::tui::work_units::InspectorAction::Pty(
                        key,
                    ));
                }
            }
            KeyCode::Char('v') => {
                if let Some(key) = self.selected_work_stage() {
                    self.open_diff(&key);
                }
            }
            KeyCode::Char('z') => self.toggle_selected_collapse(),
            KeyCode::Char(' ') => self.run_workflow(Command::PauseOrContinue),
            KeyCode::Char('g') => self.graph_grouping = self.graph_grouping.next(),
            KeyCode::Char('f') => self.open_graph_filters(),
            KeyCode::Char(digit @ '1'..='3') if self.graph_expanded.is_some() => {
                self.set_graph_tab(usize::from(digit as u8 - b'1'));
            }
            KeyCode::Char(digit @ '1'..='4') => {
                self.relations.toggle(usize::from(digit as u8 - b'1'));
            }
            KeyCode::Char('c') => self.open_graph_comment(),
            KeyCode::Char('e') => self.open_flow_edit(),
            KeyCode::Char('a') => self.open_flow_add_dependent(),
            KeyCode::Char('S') => self.open_flow_split(),
            KeyCode::Char('h') => self.run_workflow(Command::Plans),
            KeyCode::Char('D') | KeyCode::Delete | KeyCode::Backspace => self.open_flow_retire(),
            KeyCode::Char('l') => self.toggle_flow_link(),
            KeyCode::Char('s') => self.open_live_steer(),
            KeyCode::Char('R') => self.run_workflow(Command::OpenRigorPicker),
            KeyCode::Enter => {
                if self.graph_link_source.is_some() {
                    self.toggle_flow_link();
                } else {
                    let target = self
                        .selected_work_stage()
                        .unwrap_or_else(|| self.selected.clone());
                    self.open_details(target);
                }
            }
            _ => {}
        }
        true
    }

    fn open_graph_comment(&mut self) {
        let target = self
            .selected_work_stage()
            .unwrap_or_else(|| self.selected.clone());
        let input = self.get_comment_draft(&target);
        self.editor = Some(Editor {
            target,
            input,
            diff_anchor: None,
        });
    }

    fn open_graph_diff(&mut self) {
        let key = self
            .graph_expanded
            .as_deref()
            .unwrap_or(&self.selected)
            .to_owned();
        let historical = self
            .details
            .as_ref()
            .is_some_and(|details| details.selected_round.is_some());
        if historical && self.graph_expanded.is_some() {
            if let Some((_, task)) = key.split_once(':') {
                self.diff = Some(DiffView::new(task.to_owned()));
            }
        } else {
            self.open_diff(&key);
        }
    }
}

fn graph_direction(code: KeyCode) -> Option<(i32, i32)> {
    match code {
        KeyCode::Left => Some((-1, 0)),
        KeyCode::Right => Some((1, 0)),
        KeyCode::Up => Some((0, -1)),
        KeyCode::Down => Some((0, 1)),
        _ => None,
    }
}

fn visible_graph_key(graph: &Graph, key: &str) -> Option<String> {
    graph
        .node(key)
        .filter(|node| node.visible)
        .map(|node| node.key.clone())
}
