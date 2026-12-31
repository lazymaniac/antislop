//! What happened while the user was away, told at the reception: a card over
//! the lower edge of the graph that takes no key and leaves by itself.

use super::App;
use super::agent_menu::Ink;
use super::graph::{RECEPTIONIST, receptionist};
use super::theme::Theme;
use super::view::{News, clean_line};
use crate::lean::AttentionKind;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

const WIDTH: u16 = 104;
/// Columns of what became of the tasks, before their titles.
const LABEL: usize = 18;
/// The light over the reception.
pub(super) const MINT: Color = Color::Rgb(0xa4, 0xdf, 0xcc);

/// As many of `titles` as fit into `width`, and how many more there are.
fn enumerate(titles: &[&str], width: usize, theme: &Theme) -> String {
    let titles: Vec<_> = titles.iter().map(|title| clean_line(title)).collect();
    let more = |shown: usize| match titles.len() - shown {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    for shown in (2..=titles.len()).rev() {
        let text = format!("{}{}", titles[..shown].join(" · "), more(shown));
        if text.width() <= width {
            return text;
        }
    }
    let Some(first) = titles.first() else {
        return String::new();
    };
    let more = more(1);
    format!(
        "{}{more}",
        theme.fit(first, width.saturating_sub(more.width()))
    )
}

fn away_words(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0..60 => format!("{minutes} min"),
        60..1440 => format!("{} h {} min", minutes / 60, minutes % 60),
        _ => format!("{} d {} h", minutes / 1440, minutes % 1440 / 60),
    }
}

/// One line for each thing that became of tasks, and first what waits for the
/// user. A stop that does is not told twice.
fn told(
    news: &News<'_>,
    waiting: &[&str],
    width: usize,
    (theme, ink): (&Theme, &Ink),
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let room = width.saturating_sub(LABEL);
    let mut tell = |sign: &str, count: usize, what: &str, style: Style, about: String| {
        let label = format!("{} {count} {what}", theme.chrome(sign));
        lines.push(Line::from(vec![
            Span::styled(format!("{label:<LABEL$}"), ink.paper.patch(style)),
            Span::styled(theme.clean(&about), ink.text),
        ]));
    };
    let needs = match waiting {
        [_] => "needs you",
        _ => "need you",
    };
    let mut stopped = news.stopped.clone();
    stopped.retain(|title| !waiting.contains(title));
    let kinds = [
        ("!", needs, theme.decision(), waiting),
        ("✗", "stopped", theme.err(), &stopped),
        ("←", "came back", theme.warn(), &news.sent_back),
        ("✓", "done", theme.ok(), &news.done),
    ];
    for (sign, what, style, titles) in kinds {
        if !titles.is_empty() {
            let about = enumerate(titles, room, theme);
            tell(sign, titles.len(), what, style, about);
        }
    }
    if news.finished {
        lines.push(Line::styled("That was the whole plan.", ink.text));
    }
    lines
}

/// The place of a card of the reception and of the text in it.
pub(super) struct Layout {
    pub(super) card: Rect,
    /// Columns from the inner left edge to the text.
    beside: u16,
    pictured: bool,
}

impl Layout {
    pub(super) fn new(area: Rect, theme: &Theme) -> Self {
        let margin = if area.width >= 80 { 2 } else { 0 };
        let width = WIDTH.min(area.width - 2 * margin);
        let pictured = theme.office_cards() && width >= 80;
        let beside = if pictured { RECEPTIONIST.0 + 3 } else { 1 };
        Self {
            card: Rect::new(area.x + margin, area.y, width, 0),
            beside,
            pictured,
        }
    }

    pub(super) fn text_width(&self) -> u16 {
        self.card.width.saturating_sub(self.beside + 3)
    }

    /// Puts a card with `lines` of text on the lower edge of `area`. One that
    /// hides most of the graph helps nobody.
    pub(super) fn settle(&mut self, lines: usize, area: Rect) -> bool {
        let least = if self.pictured { RECEPTIONIST.1 } else { 0 };
        let rows = (lines as u16).max(least) + 2;
        self.card.y = area.bottom().saturating_sub(rows);
        self.card.height = rows;
        rows * 2 <= area.height + 2
    }

    /// The first row of a card, which says what it is about.
    pub(super) fn heading(&self, title: &str, (theme, ink): (&Theme, &Ink)) -> Line<'static> {
        let mut head = Vec::new();
        if self.pictured {
            head.push(Span::styled(" Reception ", ink.chosen.bg(MINT)));
            head.push(Span::styled(" ", ink.paper));
        }
        let bold = ink.text.add_modifier(Modifier::BOLD);
        head.push(Span::styled(theme.chrome(title), bold));
        Line::from(head)
    }
}

impl App {
    /// Draws the report of an absence over the graph in `area`, if there is
    /// one and nothing else lies there.
    pub(super) fn draw_absence(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        self.presence.area = Rect::default();
        if self.agent_menu.is_some() || self.graph_expanded.is_some() || area.width < 40 {
            return;
        }
        let ink = Ink::new(theme, MINT);
        let mut layout = Layout::new(area, theme);
        let Some(text) = self.absence_text(&layout, (theme, &ink)) else {
            return;
        };
        if layout.settle(text.len(), area) {
            self.draw_reception(frame, &layout, text, (theme, &ink));
            self.presence.area = layout.card;
        }
    }

    pub(super) fn draw_reception(
        &self,
        frame: &mut Frame,
        layout: &Layout,
        text: Vec<Line<'static>>,
        (theme, ink): (&Theme, &Ink),
    ) {
        let block = Block::bordered()
            .border_set(theme.borders())
            .border_style(ink.frame)
            .style(ink.paper);
        let inner = block.inner(layout.card);
        frame.render_widget(Clear, layout.card);
        frame.render_widget(block, layout.card);
        if layout.pictured {
            let window = Rect::new(inner.x + 1, inner.y, RECEPTIONIST.0, RECEPTIONIST.1);
            receptionist(window, frame.buffer_mut(), theme, self.scene_tick());
        }
        let width = layout.text_width();
        let place = Rect::new(inner.x + layout.beside, inner.y, width, inner.height);
        frame.render_widget(Paragraph::new(text).style(ink.paper), place);
    }

    fn absence_text(
        &mut self,
        layout: &Layout,
        (theme, ink): (&Theme, &Ink),
    ) -> Option<Vec<Line<'static>>> {
        let (since, away) = self.absence(crate::lean::store::now_ms())?;
        let session = self.active_conversation_key();
        // What became of a whole session is said below, or in its own card.
        let waiting = self.attention.items_of(&session);
        let waiting = waiting.filter(|item| item.kind != AttentionKind::SessionCompletion);
        let waiting: Vec<_> = waiting.map(|item| item.title.as_str()).collect();
        let news = self.view.news_since(since);
        let title = format!("While you were away · {}", away_words(away));
        let mut text = vec![layout.heading(&title, (theme, ink)), Line::default()];
        let width = usize::from(layout.text_width());
        text.extend(told(&news, &waiting, width, (theme, ink)));
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_stay_whole_as_long_as_they_fit() {
        let theme = Theme::new(true, false);
        let said = |titles: &[&str], width| enumerate(titles, width, &theme);
        assert_eq!(said(&["One", "Two"], 20), "One · Two");
        assert_eq!(
            said(&["One", "Two", "Three of them"], 20),
            "One · Two and 1 more"
        );
        assert_eq!(
            said(&["A long first title", "Two"], 20),
            "A long f… and 1 more"
        );
        assert_eq!(said(&["A long first title"], 12), "A long firs…");
        assert_eq!(said(&[], 12), "");
    }

    #[test]
    fn a_stop_that_needs_the_user_is_told_once_and_first() {
        let theme = Theme::new(false, true);
        let news = News {
            done: vec!["One"],
            stopped: vec!["Two", "Three"],
            ..News::default()
        };
        let lines = told(&news, &["Two"], 60, (&theme, &Ink::new(&theme, MINT)));
        let lines: Vec<_> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            [
                "! 1 needs you     Two",
                "x 1 stopped       Three",
                "+ 1 done          One"
            ]
        );
    }

    #[test]
    fn an_absence_is_told_in_its_two_largest_units() {
        let told = [16, 192, 1_440 * 2 + 65].map(|minutes| away_words(minutes * 60_000));
        assert_eq!(told, ["16 min", "3 h 12 min", "2 d 1 h"]);
    }
}
