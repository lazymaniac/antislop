//! Color and text operations for the shared TUI theme.

use super::super::sanitize::sanitize;
use super::rendering_variable;
use super::tokens::{ASCII, Glyphs, PIXELS, UNICODE};
use super::tokens::{Theme, Tone, ayu, tone};
use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn fg(color: Color) -> Style {
    Style::default().fg(color)
}

fn card_style(bg: Color, text: Color) -> Style {
    Style::default().bg(bg).fg(text)
}

impl Theme {
    pub fn new(color: bool, ascii: bool) -> Self {
        Self {
            color,
            ascii,
            office: false,
            fine_pixels: None,
        }
    }

    pub(in crate::lean::tui) fn with_fine_pixels(mut self, fine: Option<bool>) -> Self {
        self.fine_pixels = fine;
        self
    }

    /// The same theme with the look of the office switched on or off.
    pub fn with_office(mut self, office: bool) -> Self {
        self.office = office;
        self
    }

    /// Whether the screen can really show the look of the office: it is all
    /// color and block glyphs, so `NO_COLOR` and ASCII mode stay classic.
    pub fn office_cards(&self) -> bool {
        self.office && self.color && !self.ascii
    }

    /// Any nonempty NO_COLOR disables application colors; any nonempty
    /// ANTISLOP_ASCII selects ASCII chrome. Otherwise the first nonempty
    /// LC_ALL/LC_CTYPE/LANG selects Unicode only for a UTF-8 locale.
    pub fn from_env() -> Self {
        let no_color = rendering_variable("NO_COLOR").is_some_and(|v| !v.is_empty());
        let ascii = if rendering_variable("ANTISLOP_ASCII").is_some_and(|v| !v.is_empty()) {
            true
        } else {
            let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
                .iter()
                .find_map(|name| {
                    rendering_variable(name)?
                        .into_string()
                        .ok()
                        .filter(|v| !v.is_empty())
                })
                .unwrap_or_default()
                .to_ascii_lowercase();
            !(locale.contains("utf-8") || locale.contains("utf8"))
        };
        Self::new(!no_color, ascii)
    }

    pub fn glyphs(&self) -> &'static Glyphs {
        if self.ascii {
            &ASCII
        } else if self.office_cards() {
            &PIXELS
        } else {
            &UNICODE
        }
    }

    /// One frame of the busy indicator for the given UI tick.
    pub fn spinner(&self, tick: u64) -> &'static str {
        let frames = self.glyphs().spinner;
        frames[(tick as usize) % frames.len()]
    }

    /// The icon that tells agent kinds apart: `key` is a graph node key.
    pub fn role_icon(&self, key: &str) -> &'static str {
        let g = self.glyphs();
        match key.split_once(':').map_or(key, |(role, _)| role) {
            "worker" => g.worker,
            "reviewer" => g.reviewer,
            "plan_reviewer" | "plan-reviewer" => g.plan_reviewer,
            "auditor" => g.auditor,
            _ => g.orchestrator,
        }
    }

    /// The accent color of an agent kind; `kind` is the task's work kind.
    pub fn role_accent(&self, key: &str, kind: &str) -> Style {
        let style = self.pick(fg(ayu::CYAN), Style::default());
        let _ = kind;
        if key.starts_with("reviewer:") {
            style.add_modifier(Modifier::DIM)
        } else {
            style
        }
    }

    fn pick(&self, color: Style, plain: Style) -> Style {
        if self.color { color } else { plain }
    }

    pub fn text(&self) -> Style {
        self.pick(fg(ayu::FG), Style::default())
    }

    /// The moving activity marker along a graph card's edge.
    pub fn progress_marker(&self) -> Style {
        self.pick(
            fg(Color::White),
            Style::default().add_modifier(Modifier::REVERSED),
        )
    }

    pub fn dim(&self) -> Style {
        self.pick(fg(ayu::DIM), Style::default().add_modifier(Modifier::DIM))
    }

    pub fn faint(&self) -> Style {
        self.pick(fg(ayu::FAINT), Style::default().add_modifier(Modifier::DIM))
    }

    pub fn accent(&self) -> Style {
        self.pick(fg(ayu::CYAN), Style::default().add_modifier(Modifier::BOLD))
    }

    pub fn title(&self) -> Style {
        self.pick(
            fg(ayu::TITLE),
            Style::default().add_modifier(Modifier::BOLD),
        )
    }

    /// Header and footer bars.
    pub fn bar(&self) -> Style {
        self.pick(card_style(ayu::LINE, ayu::FG), Style::default())
    }

    /// Full-panel overlays (details, palette, dialogs).
    pub fn overlay(&self) -> Style {
        self.pick(card_style(ayu::BG, ayu::FG), Style::default())
    }

    /// What is behind all panels.
    pub(in crate::lean::tui) fn backdrop(&self) -> Style {
        if self.office_cards() {
            card_style(ayu::BACKDROP, ayu::FG)
        } else {
            self.overlay()
        }
    }

    /// An empty panel on top of the others.
    pub(in crate::lean::tui) fn dialog(
        &self,
        frame: &mut ratatui::Frame,
        area: ratatui::layout::Rect,
    ) {
        frame.render_widget(ratatui::widgets::Clear, area);
        frame.render_widget(ratatui::widgets::Block::new().style(self.card()), area);
        if self.office_cards() {
            crate::lean::tui::graph::frame_dialog(frame.buffer_mut(), area);
        }
    }

    pub fn terminal(&self) -> Style {
        self.pick(card_style(ayu::TERMINAL, ayu::FG), Style::default())
    }

    pub fn card(&self) -> Style {
        self.pick(card_style(ayu::PANEL, ayu::FG), Style::default())
    }

    /// Floating overlays above the graph.
    pub fn panel(&self) -> Style {
        self.pick(card_style(ayu::LINE, ayu::FG), Style::default())
    }

    /// The focused card or the active composer.
    pub fn raised(&self) -> Style {
        self.pick(card_style(ayu::RAISED, ayu::TITLE), Style::default())
    }

    pub fn selected(&self) -> Style {
        self.pick(
            card_style(ayu::SELECTION, ayu::FG),
            Style::default().add_modifier(Modifier::REVERSED),
        )
    }

    /// The title row of an open graph card: a lit strip above its tabs.
    pub fn card_header(&self) -> Style {
        self.pick(
            card_style(ayu::SELECTION, ayu::TITLE),
            Style::default().add_modifier(Modifier::REVERSED),
        )
        .add_modifier(Modifier::BOLD)
    }

    /// The tab strip of an open graph card; the tabs not shown sit on it.
    pub fn tab_strip(&self) -> Style {
        self.pick(card_style(ayu::LINE, ayu::FG), Style::default())
    }

    pub(in crate::lean::tui) fn workbench_tab_bar(&self) -> Style {
        self.pick(
            card_style(ayu::WORKBENCH_TAB_BAR, ayu::FG),
            Style::default(),
        )
    }

    /// The tab an open graph card shows: a filled label on the strip.
    pub fn tab_active(&self) -> Style {
        self.pick(
            card_style(ayu::SELECTION, ayu::FG),
            Style::default().add_modifier(Modifier::REVERSED),
        )
        .add_modifier(Modifier::BOLD)
    }

    /// The primary phase action above the composer: a filled, bold button.
    pub fn button(&self) -> Style {
        self.pick(
            card_style(ayu::CYAN, ayu::BG),
            Style::default().add_modifier(Modifier::REVERSED),
        )
        .add_modifier(Modifier::BOLD)
    }

    pub fn separator(&self, _focused: bool) -> Style {
        self.pick(fg(ayu::FAINT), Style::default())
    }

    /// The frame of a dialog on top of everything else.
    pub(in crate::lean::tui) fn frame(&self) -> Style {
        if self.office_cards() {
            fg(ayu::FRAME)
        } else {
            self.separator(true)
        }
    }

    pub fn focus_surface(&self) -> Style {
        self.pick(card_style(ayu::SELECTION, ayu::FG), Style::default())
    }

    pub fn metadata(&self) -> Style {
        self.pick(fg(ayu::DIM), Style::default().add_modifier(Modifier::DIM))
    }

    pub fn decision(&self) -> Style {
        self.pick(
            fg(ayu::GOLD),
            Style::default().add_modifier(Modifier::REVERSED),
        )
    }

    pub fn status(&self, status: &str) -> Style {
        let color = match tone(status) {
            Tone::Active => ayu::CYAN,
            Tone::Done => ayu::CYAN,
            Tone::Failed => ayu::RED,
            Tone::Waiting => ayu::GOLD,
            Tone::Queued => ayu::DIM,
        };
        self.pick(fg(color), Style::default())
    }

    pub fn status_glyph(&self, status: &str) -> &'static str {
        let g = self.glyphs();
        match tone(status) {
            Tone::Active => g.active,
            Tone::Done => g.done,
            Tone::Failed => g.failed,
            Tone::Waiting => g.paused,
            Tone::Queued => g.queued,
        }
    }

    /// A checklist box: open tasks are empty, others carry their status glyph.
    pub fn checkbox(&self, status: &str) -> String {
        match tone(status) {
            Tone::Queued => "[ ]".into(),
            _ => format!("[{}]", self.status_glyph(status)),
        }
    }

    /// A stable color for a message sender or recipient.
    pub fn person(&self, name: &str) -> Style {
        let color = match name {
            "user" | "You" => ayu::BLUE,
            "orchestrator" => ayu::PURPLE,
            "*" => ayu::YELLOW,
            _ => ayu::CYAN,
        };
        self.pick(fg(color), Style::default())
    }

    pub fn edge(&self, kind: &str) -> Style {
        let color = match kind {
            "reviews" | "reviewed by" => ayu::GREEN,
            "depends_on" | "depends on" => ayu::YELLOW,
            "communicates_with" | "communicates with" => ayu::PURPLE,
            _ => ayu::DIM,
        };
        self.pick(fg(color), Style::default())
    }

    pub fn ok(&self) -> Style {
        self.pick(fg(ayu::GREEN), Style::default())
    }

    pub fn info(&self) -> Style {
        self.pick(fg(ayu::CYAN), Style::default())
    }

    pub fn warn(&self) -> Style {
        self.pick(fg(ayu::YELLOW), Style::default())
    }

    pub fn err(&self) -> Style {
        self.pick(fg(ayu::RED), Style::default())
    }

    pub fn purple(&self) -> Style {
        self.pick(fg(ayu::PURPLE), Style::default())
    }

    pub fn warning(&self) -> Style {
        self.pick(
            fg(ayu::YELLOW),
            Style::default().add_modifier(Modifier::BOLD),
        )
    }

    /// Unaccepted work after a review: orange, bold without color.
    pub fn caution(&self) -> Style {
        self.pick(
            fg(ayu::ORANGE),
            Style::default().add_modifier(Modifier::BOLD),
        )
    }

    pub fn error(&self) -> Style {
        self.pick(fg(ayu::RED), Style::default().add_modifier(Modifier::BOLD))
    }

    /// Sanitizes document/user text without changing its Unicode graphemes.
    pub fn clean(&self, text: &str) -> String {
        sanitize(text)
    }

    /// Selects glyphs for application-owned chrome, never document or CLI text.
    pub fn chrome(&self, text: &str) -> String {
        if self.ascii {
            text.graphemes(true)
                .map(super::ascii::chrome_grapheme)
                .collect()
        } else {
            text.to_owned()
        }
    }

    /// Applies the color policy to application styles, including named/indexed colors.
    pub fn style(&self, mut style: Style) -> Style {
        if !self.color {
            if style.fg == Some(ayu::DIM) || style.fg == Some(ayu::FAINT) {
                style = style.add_modifier(Modifier::DIM);
            }
            style.fg = None;
            style.bg = None;
            style.underline_color = None;
        }
        style
    }

    pub fn line(&self, mut line: ratatui::text::Line<'static>) -> ratatui::text::Line<'static> {
        line.style = self.style(line.style);
        for span in &mut line.spans {
            span.style = self.style(span.style);
        }
        line
    }

    pub fn borders(&self) -> ratatui::symbols::border::Set<'static> {
        if self.ascii {
            ratatui::symbols::border::Set {
                top_left: "+",
                top_right: "+",
                bottom_left: "+",
                bottom_right: "+",
                vertical_left: "|",
                vertical_right: "|",
                horizontal_top: "-",
                horizontal_bottom: "-",
            }
        } else if self.office_cards() {
            ratatui::symbols::border::QUADRANT_OUTSIDE
        } else {
            ratatui::symbols::border::PLAIN
        }
    }

    /// The lines of `borders` for a rule inside a panel.
    pub(in crate::lean::tui) fn rules(&self) -> ratatui::symbols::border::Set<'static> {
        if self.office_cards() {
            ratatui::symbols::border::Set {
                horizontal_top: "▂",
                ..self.borders()
            }
        } else {
            self.borders()
        }
    }

    /// Cuts text to a display width, marking the cut with an ellipsis.
    pub fn fit(&self, text: &str, width: usize) -> String {
        if text.width() <= width {
            return text.into();
        }
        let ellipsis = self.glyphs().ellipsis;
        let ellipsis_w = ellipsis.width();
        let room = width.saturating_sub(ellipsis_w);
        let mut out = String::new();
        let mut used = 0;
        for g in text.graphemes(true) {
            let w = g.width();
            if used + w > room {
                break;
            }
            out.push_str(g);
            used += w;
        }
        if width >= ellipsis_w {
            out.push_str(ellipsis);
        }
        out
    }
}
