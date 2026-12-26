use super::*;

impl App {
    pub(super) fn toggle_focus(&mut self) {
        if self.navigation.background_focus == Focus::Graph {
            self.cycle_work_stage(false);
            return;
        }
        self.set_focus(match self.navigation.background_focus {
            Focus::Chat => Focus::Graph,
            Focus::Graph => Focus::Chat,
        });
    }
}
