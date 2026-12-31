//! The pages of the help. The first one says what the user looks at and which
//! keys work there. The others are the manual, with the topics about that
//! place first.

use super::{Help, Rows};
use crate::lean::guide::{Row, TOPICS, Topic};
use crate::lean::tui::{theme::Theme, wrap};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

impl Help {
    /// What is on the screen where the help was opened.
    fn about(self) -> &'static str {
        match self {
            Help::Chat => "What you write goes to the agent named above the text field.",
            Help::Graph => {
                "Every card, or room in pixel art, is one agent. It shows what the agent does now. Agents further down wait for those above."
            }
            Help::Details => {
                "One agent: what it was asked, its terminal, its changes and its messages."
            }
            Help::Diff => "What the agent changed. A comment on a line goes to the agents.",
            Help::Comment => "Your comment goes to the agents with the place it is about.",
            Help::Plan => "The tasks and what each must reach. The work starts when you accept.",
            Help::History => "Earlier plans of this session, to read only.",
            Help::Config => {
                "How antislop works, for all projects or only for this one. Every change is saved at once."
            }
            Help::Review => {
                "A review lists what is wrong with code that exists. It changes nothing until you create a fix plan."
            }
        }
    }

    /// The topics about this place.
    fn related(self) -> &'static [&'static str] {
        match self {
            Help::Chat | Help::Graph | Help::Comment => &["start", "agents"],
            Help::Details | Help::Diff => &["start", "checks", "approvals", "fallback"],
            Help::Plan | Help::History => &["start", "agents", "checks"],
            Help::Config => &["settings", "checks", "fallback"],
            Help::Review => &["review", "fix", "security", "checks"],
        }
    }

    pub(in crate::lean::tui) fn pages() -> usize {
        TOPICS.len() + 1
    }

    /// The topic on `page`, or none on the page with the keys.
    pub(in crate::lean::tui) fn topic(self, page: usize) -> Option<&'static Topic> {
        let related = self.related();
        let named = |name: &&str| TOPICS.iter().find(|topic| topic.name == *name);
        let others = TOPICS.iter().filter(|topic| !related.contains(&topic.name));
        let mut topics = related.iter().filter_map(named).chain(others);
        topics.nth(page.checked_sub(1)?)
    }

    /// The rows above the keys. A very small window has no place for them.
    pub(super) fn introduction(self, inner: usize) -> Vec<String> {
        if inner < 26 {
            return Vec::new();
        }
        let titles: Vec<_> = (1..=self.related().len())
            .filter_map(|page| self.topic(page))
            .map(Topic::title)
            .collect();
        let more = format!("←/→ explains more: {}", titles.join(" · "));
        let texts = [self.about(), &more, ""];
        let rows = texts.iter().flat_map(|text| wrap(text, inner));
        rows.map(|row| row.trim_end().to_owned()).collect()
    }

    pub(super) fn title(self, page: usize, (width, scrolls): (u16, bool)) -> String {
        let Some(topic) = self.topic(page) else {
            return keys_title(width, scrolls).into();
        };
        let (title, pages) = (topic.title(), Self::pages());
        let place = format!("{}/{pages}", page + 1);
        match (width, scrolls) {
            (76.., true) => format!(" {title} · {place} · ←/→ turn · ↑/↓ scroll · Esc closes "),
            (60.., _) => format!(" {title} · {place} · ←/→ turn · Esc closes "),
            (26.., _) => format!(" {place} ←/→ · {title}"),
            _ => format!("{place} {title}"),
        }
    }
}

fn keys_title(width: u16, scrolls: bool) -> &'static str {
    match (scrolls, width) {
        (true, 50..) => " help · ←/→ topics · ↑/↓ scroll · Esc closes ",
        (false, 40..) => " help · ←/→ topics · Esc closes ",
        (true, 38..) => " help · ←/→ topics · ↑/↓ · Esc ",
        (_, 27..) => " help · ←/→ topics · Esc ",
        (false, 14..) => " help · Esc ",
        (true, 12..) => "help ↑/↓ Esc",
        (false, 12..) => " help · Esc ",
        _ => " help ",
    }
}

/// The rows of `topic`. What stands between backticks is a key or a name.
pub(super) fn topic_rows(topic: &Topic, inner: usize, theme: &Theme) -> Rows {
    let heading = theme.title().add_modifier(Modifier::BOLD);
    let mut quoted = false;
    let rows = topic.rows(inner).into_iter().map(|row| match row {
        Row::Heading(text) => Line::styled(theme.chrome(&text), heading),
        Row::Sample(text) => Line::styled(text, theme.accent()),
        Row::Text(text) if theme.color => {
            let mut spans = Vec::new();
            for (index, part) in theme.chrome(&text).split('`').enumerate() {
                quoted ^= index > 0;
                let style = if quoted { theme.accent() } else { theme.text() };
                spans.push(Span::styled(part.to_owned(), style));
            }
            Line::from(spans)
        }
        Row::Text(text) => Line::raw(theme.chrome(&text)),
    });
    rows.collect()
}

#[cfg(test)]
mod tests;
