use super::super::*;

impl App {
    pub(super) fn draw_chat(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        if area.is_empty() {
            return;
        }
        let status_height =
            u16::from(self.sending || self.view.activity.is_some() || !self.view.idle);
        let [transcript, activity] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(status_height)]).areas(area);
        self.draw_transcript(frame, transcript, theme);
        self.draw_sending(frame, activity, theme);
    }

    fn draw_sending(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let text = if self.sending {
            format!("{} orchestrator sending…", theme.spinner(self.tick))
        } else if let Some(activity) = &self.view.activity {
            activity.clone()
        } else if !self.view.idle {
            "waiting for the orchestrator to start".into()
        } else {
            String::new()
        };
        frame.render_widget(Paragraph::new(theme.clean(&text)).style(theme.dim()), area);
    }
}
