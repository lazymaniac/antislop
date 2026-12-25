use super::super::super::*;

impl App {
    pub(super) fn route_compose_shortcut(&mut self) -> bool {
        if self.compose_shortcut_taken() {
            return false;
        }
        if matches!(self.navigation.target, WorkbenchTarget::Agent(_))
            && self.navigation.screen == Screen::Workbench
            && self.details.is_some()
        {
            if !self.prepare_message_editor() {
                return true;
            }
            if let Some(details) = &mut self.details {
                if details.selected_round.is_some() {
                    self.notice = Some("Select the live round to send a message.".into());
                    return true;
                }
                details.editing = true;
            }
        }
        self.navigation.focus = NavigationFocus::Composer;
        self.navigation.background_focus = Focus::Chat;
        if self.prompt_focus == decision_queue::PromptFocus::Dismissed {
            self.prompt_focus = decision_queue::PromptFocus::Idle;
        }
        true
    }

    fn compose_shortcut_taken(&self) -> bool {
        self.plan_view.is_some()
            || self.editor.is_some()
            || self.flow_editor.is_some()
            || self.graph_filters.is_some()
            || self.interview_visible()
            || self
                .details
                .as_ref()
                .is_some_and(|details| details.editing || details.searching)
    }
}
