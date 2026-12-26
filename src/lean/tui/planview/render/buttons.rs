use super::super::*;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
struct ButtonState {
    drafts: usize,
    decidable: bool,
    acceptable: bool,
}

impl PlanView {
    pub(super) fn draw_buttons(
        &mut self,
        frame: &mut Frame,
        bar_area: Rect,
        view: &View,
        theme: &Theme,
    ) {
        let actions = Rect::new(
            bar_area.x,
            bar_area.y + u16::from(bar_area.height >= 3),
            bar_area.width,
            u16::from(!bar_area.is_empty()),
        );
        let btn_cols = self.button_areas(actions);
        let drafts = view.draft_plan_comments().len();
        let decidable = view.plan_proposed();
        let acceptable = decidable && view.open_plan_comments().is_empty();
        let state = ButtonState {
            drafts,
            decidable,
            acceptable,
        };
        self.draw_button_group(frame, btn_cols, view, theme, state);
        if bar_area.height > 1 {
            let width = usize::from(bar_area.width);
            let hints = if self.held {
                move_hint(theme, width, true)
            } else {
                theme.chrome(&fit_hint(
                    &[
                        "b pane",
                        "↑/↓ select",
                        "c comment line",
                        "D remove task",
                        "M regime",
                        "? help",
                        ": actions",
                        "Tab action",
                        "Esc back",
                    ],
                    width,
                    true,
                ))
            };
            frame.render_widget(
                Paragraph::new(hints).style(theme.dim()),
                Rect::new(bar_area.x, bar_area.bottom() - 1, bar_area.width, 1),
            );
        }
    }

    fn draw_button_group(
        &self,
        frame: &mut Frame,
        areas: [Rect; 5],
        view: &View,
        theme: &Theme,
        state: ButtonState,
    ) {
        for (index, button) in [
            BottomButton::Accept,
            BottomButton::Reject,
            BottomButton::CommentWholePlan,
            BottomButton::Review,
            BottomButton::Regime,
        ]
        .into_iter()
        .enumerate()
        {
            self.draw_button(frame, areas[index], button, view, theme, state);
        }
    }

    fn button_areas(&mut self, bar_area: Rect) -> [Rect; 5] {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(20); 5])
            .split(bar_area);
        self.button_rects = [cols[0], cols[1], cols[2], cols[3], cols[4]];
        self.button_rects
    }

    fn draw_button(
        &self,
        frame: &mut Frame,
        rect: Rect,
        button: BottomButton,
        view: &View,
        theme: &Theme,
        state: ButtonState,
    ) {
        let (mut label, mut short, tone) = self.button_label_tone(button, view, state);
        if self.held {
            let key_prefix = "1 ".len();
            label = label.split_off(key_prefix);
            short = &short[key_prefix..];
        }
        let active = self.button == button;
        let style = self.button_style(theme, tone, active);
        frame.render_widget(Block::default().style(style), rect);
        let room = usize::from(rect.width.saturating_sub(2));
        let label = if label.width() <= room {
            label.as_str()
        } else if self.held || short.width() <= room {
            short
        } else {
            match button {
                BottomButton::Accept => "a",
                BottomButton::Reject => "x",
                BottomButton::CommentWholePlan => "W",
                BottomButton::Review => "V",
                BottomButton::Regime => "M",
            }
        };
        frame.render_widget(
            Paragraph::new(theme.fit(label, room))
                .style(style)
                .alignment(ratatui::layout::Alignment::Center),
            rect.inner(ratatui::layout::Margin::new(u16::from(rect.width >= 2), 0)),
        );
    }

    /// The full label and the short one for a narrow button.
    fn button_label_tone(
        &self,
        button: BottomButton,
        view: &View,
        state: ButtonState,
    ) -> (String, &'static str, Tone) {
        match button {
            BottomButton::Accept if state.acceptable => ("a accept".into(), "a accept", Tone::Done),
            BottomButton::Accept => ("a accept".into(), "a accept", Tone::Queued),
            BottomButton::Reject if state.decidable => {
                ("x reject".into(), "x reject", Tone::Failed)
            }
            BottomButton::Reject => ("x reject".into(), "x reject", Tone::Queued),
            BottomButton::CommentWholePlan => ("W comment plan".into(), "W comment", Tone::Active),
            BottomButton::Review if state.drafts > 0 => {
                ("V send review".into(), "V review", Tone::Done)
            }
            BottomButton::Review => ("V no drafts".into(), "V review", Tone::Queued),
            BottomButton::Regime => (
                format!("M regime: {}", view.rigor_label()),
                "M regime",
                Tone::Active,
            ),
        }
    }

    fn button_style(&self, theme: &Theme, tone: Tone, active: bool) -> Style {
        let style = match tone {
            Tone::Done => theme.status("approved"),
            Tone::Failed => theme.error(),
            Tone::Waiting => theme.warning(),
            Tone::Active => theme.accent(),
            Tone::Queued => theme.dim(),
        };
        if active {
            theme.selected().patch(style).add_modifier(Modifier::BOLD)
        } else {
            theme.card().patch(style)
        }
    }
}
