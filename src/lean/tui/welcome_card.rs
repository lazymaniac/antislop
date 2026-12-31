//! What will happen in a session where nothing was said yet: a card over the
//! lower edge of the graph. It takes no key and leaves with the first message
//! or a code review. A tap on it opens the help.

use super::App;
use super::agent_menu::Ink;
use super::away_card::{Layout, MINT};
use super::input_owner::Mode;
use super::theme::{Theme, wrap};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;

/// Columns below which no line of the card says anything useful.
const NARROWEST: u16 = 30;

/// How a request goes on, in full and for a small screen.
const FULL: &[&str] = &[
    "1. You write below what you want.",
    "2. I ask what is unclear. You confirm the goal and who works on it.",
    "3. You accept the plan. The work starts only then.",
    "4. Agents do the work, and others check it.",
    "5. The result waits on its own branch until you merge it.",
    "",
];
const SHORT: &[&str] =
    &["Write below what you want. I ask what is unclear, you accept the plan, agents do the work."];
/// What else there is, once the text field does not take the keys.
const KEYS: &str = "? explains every screen · R reviews the code you have · C settings";
const SHORT_KEYS: &str = "A tap here or ? explains more.";
/// The same while it does.
const TYPING_KEYS: &str = "Esc leaves the text field. Then ? explains every screen.";
const SHORT_TYPING_KEYS: &str = "A tap here explains more, or Esc and ?.";

impl App {
    fn is_new_session(&self) -> bool {
        let view = &self.view;
        view.messages.is_empty()
            && view.tasks.is_empty()
            && view.goal.is_empty()
            && view.plan.is_none()
            && !view.code_reviewed
    }

    /// Draws the card over the graph in `area` as long as the session is new
    /// and nothing else lies there.
    pub(super) fn draw_welcome(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let covered = self.agent_menu.is_some()
            || self.graph_expanded.is_some()
            || !self.presence.area.is_empty();
        if covered || area.width < NARROWEST || !self.is_new_session() {
            return;
        }
        let ink = Ink::new(theme, MINT);
        let mut layout = Layout::new(area, theme);
        let (keys, short_keys) = match self.mode() {
            Mode::Text => (TYPING_KEYS, SHORT_TYPING_KEYS),
            _ => (KEYS, SHORT_KEYS),
        };
        for texts in [[FULL, &[keys]], [SHORT, &[short_keys]]] {
            let text = welcome(&texts.concat(), &layout, (theme, &ink));
            if layout.settle(text.len(), area) {
                self.draw_reception(frame, &layout, text, (theme, &ink));
                self.welcome_area = layout.card;
                return;
            }
        }
    }
}

fn welcome(texts: &[&str], layout: &Layout, (theme, ink): (&Theme, &Ink)) -> Vec<Line<'static>> {
    let width = usize::from(layout.text_width());
    let rows = texts.iter().flat_map(|text| wrap(text, width));
    let rows = rows.map(|row| Line::styled(theme.chrome(row.trim_end()), ink.text));
    let heading = layout.heading("This is how it goes", (theme, ink));
    std::iter::once(heading).chain(rows).collect()
}

#[cfg(test)]
mod tests;
