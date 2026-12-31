use super::*;
use crate::lean::tui::input_owner::InputOwner;

impl App {
    // The pointer adapter has already dispatched modal-owned events.
    pub(super) fn mouse_click(&mut self, col: u16, row: u16) {
        if self.click_plan_view(col, row) || self.click_diff_line(col, row) {
            return;
        }
        if self.content_covers_graph() {
            return;
        }
        let _ = self.click_now(col, row) || self.click_graph(col, row);
    }

    fn click_plan_view(&mut self, col: u16, row: u16) -> bool {
        let held = self.is_held(InputOwner::Plan);
        let Some(view) = &mut self.plan_view else {
            return false;
        };
        if held && !view.selects_at(col, row) {
            return true;
        }
        let picks = self.graph_link_source.is_some() && view.task_at(col, row).is_some();
        let action = view.mouse_click(col, row, &self.view);
        if held {
            self.release_hold(InputOwner::Plan);
        } else if picks {
            self.toggle_flow_link();
        } else {
            self.handle_plan_action(action);
        }
        true
    }

    fn click_diff_line(&mut self, col: u16, row: u16) -> bool {
        if self.historical_diff_selected() {
            return false;
        }
        let Some(diff) = &mut self.diff else {
            return false;
        };
        diff.click_line(col, row)
    }

    fn content_covers_graph(&self) -> bool {
        self.diff.is_some() || self.details.is_some()
    }

    /// The card on screen under a cell of the graph.
    fn card_at(&mut self, col: u16, row: u16) -> Option<String> {
        let inner = self
            .graph_area
            .filter(|area| area.contains((col, row).into()))?;
        // The layout on screen, an expanded card included.
        let graph = self.graph_for_key();
        let x = col.saturating_sub(inner.x).saturating_add(self.offset.0);
        let y = row.saturating_sub(inner.y).saturating_add(self.offset.1);
        let node = graph.nodes.iter().find(|node| {
            node.visible
                && x >= node.x
                && x < node.x.saturating_add(node.width)
                && y >= node.y
                && y < node.y.saturating_add(node.height)
        });
        node.map(|node| node.key.clone())
    }

    /// Opens the menu of the task under the pointer in the plan.
    pub(super) fn open_plan_menu_at(&mut self, col: u16, row: u16) {
        let Some(view) = &mut self.plan_view else {
            return;
        };
        let task = view.task_at(col, row);
        if let Some(task) = task.and_then(|index| self.view.tasks.get(index)) {
            view.select_task(&self.view, &task.id);
            self.open_agent_menu();
        }
    }

    /// Opens the menu of the card under the pointer.
    pub(super) fn open_menu_at(&mut self, col: u16, row: u16) {
        if let Some(card) = self.card_at(col, row) {
            self.select_node(card);
            self.set_focus(Focus::Graph);
            self.open_agent_menu();
        }
    }

    fn click_graph(&mut self, col: u16, row: u16) -> bool {
        if !self
            .graph_area
            .is_some_and(|area| area.contains((col, row).into()))
        {
            return false;
        }
        if let Some(card) = self.card_at(col, row) {
            self.select_node(card);
            if self.graph_link_source.is_some() {
                self.toggle_flow_link();
            }
        }
        self.set_focus(Focus::Graph);
        true
    }

    fn click_now(&mut self, col: u16, row: u16) -> bool {
        if !self
            .now_area
            .is_some_and(|area| area.contains((col, row).into()))
        {
            return false;
        }
        let Some((agent, visible)) = &self.now_click_target else {
            return true;
        };
        let selected = graph::card_key(&self.view, agent);
        self.selected = selected.clone();
        if !visible {
            self.graph_visibility_exception = Some(selected);
        }
        self.graph_revealed = None;
        self.set_focus(Focus::Graph);
        true
    }
}
