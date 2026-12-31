//! How the popup looks. The keys keep the last row; on a low terminal the rest
//! scrolls with the cursor.

use super::super::theme::Theme;
use super::super::view::wrap;
use super::rows::{PARTS, Row};
use super::{AgentChoice, Purpose};
use crate::lean::tasks::OptionalAgent;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

const PLANNED: &str = "planning has started";
const WIDTH: u16 = 78;
/// `[x] ` and the longest title, with a gap.
const TITLE_WIDTH: usize = 31;

/// A line and the row of an agent that it shows.
type Lines = Vec<(Line<'static>, Option<usize>)>;

impl AgentChoice {
    pub fn draw(&mut self, frame: &mut Frame, theme: &Theme) {
        let area = frame.area();
        let width = area
            .width
            .saturating_sub(4)
            .clamp(12, WIDTH)
            .min(area.width);
        let text_width = usize::from(width.saturating_sub(4)).max(1);
        let lines = self.lines(text_width, theme);
        // The borders and the keys.
        let height = (lines.len() as u16 + 3).min(area.height);
        let boxed = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, boxed);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.frame())
            .style(theme.card())
            .title(theme.fit(self.title(), text_width));
        let mut body = block.inner(boxed);
        frame.render_widget(block, boxed);
        body.height = body.height.saturating_sub(1);
        self.draw_body(frame, body, lines);
        let keys = Rect::new(body.x, body.bottom(), body.width, 1).intersection(boxed);
        let hint = theme.fit(&theme.chrome(self.keys()), text_width);
        frame.render_widget(Paragraph::new(format!(" {hint}")).style(theme.dim()), keys);
    }

    fn title(&self) -> &'static str {
        match self.purpose {
            Purpose::Scope(_) => " Who should work on this? ",
            Purpose::Goal => " Who works on this goal ",
            Purpose::Fix => " Who should work on this fix? ",
        }
    }

    fn keys(&self) -> &'static str {
        match self.purpose {
            _ if self.saving => "Saving the profiles… · Esc close",
            Purpose::Scope(_) => {
                "Space toggle · p profile · a all · 0 none · Enter start · Esc back"
            }
            Purpose::Goal | Purpose::Fix => {
                "Space toggle · p profile · a all · 0 none · Enter apply · Esc cancel"
            }
        }
    }

    /// Draws as many lines as fit, the row of the cursor among them.
    fn draw_body(&mut self, frame: &mut Frame, body: Rect, lines: Lines) {
        let room = usize::from(body.height);
        let at = lines.iter().position(|(_, row)| *row == Some(self.cursor));
        let last = lines.len().saturating_sub(room);
        let top = (at.unwrap_or(0) + 1).saturating_sub(room.max(1)).min(last);
        self.hits.clear();
        let shown = lines.into_iter().skip(top).take(room);
        for ((line, row), y) in shown.zip(body.y..) {
            let area = Rect::new(body.x, y, body.width, 1);
            frame.render_widget(Paragraph::new(line), area);
            self.hits.extend(row.map(|row| (row, area)));
        }
    }

    fn lines(&self, width: usize, theme: &Theme) -> Lines {
        let text = |text: String, style| (Line::styled(format!(" {text}"), style), None);
        let mut lines = Lines::new();
        let rows = self.rows();
        for (at, row) in rows.iter().enumerate() {
            let part = PARTS.iter().find(|(first, _)| *first == at);
            lines.extend(part.map(|(_, heading)| text((*heading).into(), theme.accent())));
            lines.push((self.row(at, row, width, theme), Some(at)));
        }
        lines.push(text(theme.fit(&self.saves(), width), theme.dim()));
        let notes: Vec<_> = rows.iter().map(|row| self.note(row, width)).collect();
        // The popup keeps its height while the cursor moves.
        let height = notes.iter().map(Vec::len).max().unwrap_or(0);
        let (note, style) = match &self.problem {
            Some(problem) => (wrap(problem, width), theme.warning()),
            None => (notes[self.cursor].clone(), theme.text()),
        };
        let note = note.into_iter().chain(std::iter::repeat(String::new()));
        lines.extend(note.take(height).map(|line| text(line, style)));
        lines
    }

    /// Where a changed profile will be saved.
    fn saves(&self) -> String {
        let Some(Ok(profiles)) = &self.profiles else {
            return String::new();
        };
        let changed = self
            .rows()
            .iter()
            .any(|row| profiles.is_changed(&row.seat()));
        if changed {
            "Enter saves the profiles for this project only".into()
        } else {
            String::new()
        }
    }

    fn row(&self, at: usize, row: &Row, width: usize, theme: &Theme) -> Line<'static> {
        let mark = match self.form(row) {
            None if row.optional().is_some() => "[ ]",
            Some(OptionalAgent::StaticChecks) => "[~]",
            _ => "[x]",
        };
        let title = format!("{mark} {}", row.title());
        let label = format!("{title:TITLE_WIDTH$}{}", theme.chrome(&self.detail(row)));
        let label = theme.fit(label.trim_end(), width);
        let padded = format!(" {label}{} ", " ".repeat(width - label.width()));
        let style = if self.locked(row) || row.optional().is_none() {
            theme.dim()
        } else {
            theme.text()
        };
        if at == self.cursor {
            Line::styled(
                padded,
                theme.selected().patch(style.remove_modifier(Modifier::DIM)),
            )
        } else {
            Line::styled(padded, style)
        }
    }

    fn detail(&self, row: &Row) -> String {
        if self.locked(row) {
            return PLANNED.into();
        }
        let light = self.form(row) == Some(&OptionalAgent::StaticChecks);
        let light = if light { "static checks only" } else { "" };
        let profile = self.profile(row);
        let parts = [profile.as_str(), light, self.reason(row)];
        let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" · ")
    }

    /// The profile that the agent of a row uses, marked when it is a new one.
    fn profile(&self, row: &Row) -> String {
        let Some(Ok(profiles)) = &self.profiles else {
            return String::new();
        };
        let name = profiles.of(&row.seat());
        if profiles.is_changed(&row.seat()) {
            format!("→ {name}")
        } else {
            name.to_owned()
        }
    }

    /// What the agent of a row does, and the reason that its row cuts off.
    fn note(&self, row: &Row, width: usize) -> Vec<String> {
        let purpose = match self.form(row) {
            Some(light @ OptionalAgent::StaticChecks) => light.purpose(),
            _ => row.purpose(self.own_agents()),
        };
        let mut note = wrap(purpose, width);
        let reason = self.reason(row);
        if !reason.is_empty() && TITLE_WIDTH + self.detail(row).width() > width {
            note.extend(wrap(&format!("Suggested: {reason}"), width));
        }
        note
    }
}
