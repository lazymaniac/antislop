//! How the popup looks. The keys keep the last row; on a low terminal the rest
//! scrolls with the cursor.

use super::super::theme::Theme;
use super::super::view::wrap;
use super::{AFTER_CODING, AgentChoice, Purpose, ROWS};
use crate::lean::tasks::OptionalAgent;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

const ALWAYS: &str = "Always: planner, plan reviewer, workers, task reviewers";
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
            .border_style(theme.separator(true))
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
            Purpose::Scope(_) => "Space toggle · a all · 0 none · Enter start · Esc back",
            Purpose::Goal | Purpose::Fix => {
                "Space toggle · a all · 0 none · Enter apply · Esc cancel"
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
        let mut lines = vec![text(theme.fit(ALWAYS, width), theme.dim())];
        for (row, agent) in ROWS.into_iter().enumerate() {
            if row == 0 {
                lines.push(text("Before coding".into(), theme.accent()));
            } else if row == AFTER_CODING {
                lines.push(text("After coding".into(), theme.accent()));
            }
            lines.push((self.row(row, agent, width, theme), Some(row)));
        }
        lines.push((Line::default(), None));
        let notes = ROWS.map(|agent| self.note(agent, width));
        // The popup keeps its height while the cursor moves.
        let height = notes.iter().map(Vec::len).max().unwrap_or(0);
        let note = notes[self.cursor].iter().cloned();
        let note = note.chain(std::iter::repeat(String::new())).take(height);
        lines.extend(note.map(|line| text(line, theme.text())));
        lines
    }

    fn row(&self, row: usize, agent: OptionalAgent, width: usize, theme: &Theme) -> Line<'static> {
        let mark = match self.form(agent) {
            None => "[ ]",
            Some(OptionalAgent::StaticChecks) => "[~]",
            Some(_) => "[x]",
        };
        let title = format!("{mark} {}", agent.title());
        let label = format!("{title:TITLE_WIDTH$}{}", theme.chrome(&self.detail(agent)));
        let label = theme.fit(label.trim_end(), width);
        let padded = format!(" {label}{} ", " ".repeat(width - label.width()));
        let style = if self.locked(agent) {
            theme.dim()
        } else {
            theme.text()
        };
        if row == self.cursor {
            Line::styled(
                padded,
                theme.selected().patch(style.remove_modifier(Modifier::DIM)),
            )
        } else {
            Line::styled(padded, style)
        }
    }

    fn detail(&self, agent: OptionalAgent) -> String {
        if self.locked(agent) {
            return PLANNED.into();
        }
        let light = self.form(agent) == Some(OptionalAgent::StaticChecks);
        let light = if light { "static checks only" } else { "" };
        let parts = [light, self.reason(agent)];
        let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" · ")
    }

    /// What the agent of a row does, and the reason that its row cuts off.
    fn note(&self, agent: OptionalAgent, width: usize) -> Vec<String> {
        let mut note = wrap(self.form(agent).unwrap_or(agent).purpose(), width);
        if TITLE_WIDTH + self.detail(agent).width() > width {
            note.extend(wrap(&format!("Suggested: {}", self.reason(agent)), width));
        }
        note
    }
}
