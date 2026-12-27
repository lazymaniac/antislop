//! The content of the review screen as scrolled rows.

use super::super::super::review::{Hit, ReviewScreen};
use super::super::super::view::wrap;
use super::super::super::*;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Row {
    spans: Vec<Span<'static>>,
    width: u16,
    /// Clickable columns of this row.
    hits: Vec<(u16, u16, Hit)>,
    /// The column of the text cursor.
    pub cursor: Option<u16>,
    focused: bool,
}

impl Row {
    pub fn focused(focused: bool) -> Self {
        Self {
            focused,
            ..Self::default()
        }
    }

    pub fn push(&mut self, text: impl Into<String>, style: Style) {
        let text = text.into();
        self.width = self.width.saturating_add(text.width() as u16);
        self.spans.push(Span::styled(text, style));
    }

    pub fn button(&mut self, text: impl Into<String>, style: Style, hit: Hit) {
        let start = self.width;
        self.push(text, style);
        self.hits.push((start, self.width - start, hit));
    }

    pub fn width(&self) -> u16 {
        self.width
    }
}

pub(super) struct Rows {
    pub width: usize,
    rows: Vec<Row>,
}

impl Rows {
    pub fn new(width: u16) -> Self {
        Self {
            width: usize::from(width),
            rows: Vec::new(),
        }
    }

    pub fn push(&mut self, row: Row) {
        self.rows.push(row);
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Text wrapped under an indent.
    pub fn text(&mut self, indent: usize, text: &str, style: Style) {
        for line in wrap(text, self.width.saturating_sub(indent).max(1)) {
            let mut row = Row::default();
            row.push(format!("{}{line}", " ".repeat(indent)), style);
            self.push(row);
        }
    }

    /// Draws the rows from the scroll position, keeping a focused row in view
    /// after it was typed in, and notes what a click can reach. `typing` shows
    /// the text cursor.
    pub fn show(self, frame: &mut Frame, area: Rect, screen: &mut ReviewScreen, typing: bool) {
        let height = usize::from(area.height);
        let focused = self.rows.iter().position(|row| row.focused);
        if let Some(focus) = focused.filter(|_| screen.follow_focus) {
            screen.scroll = screen
                .scroll
                .min(focus)
                .max((focus + 1).saturating_sub(height));
        }
        screen.scroll = screen.scroll.min(self.rows.len().saturating_sub(height));
        let shown = self.rows.into_iter().skip(screen.scroll).take(height);
        for (y, row) in (area.y..).zip(shown) {
            let line = Rect::new(area.x, y, area.width, 1);
            frame.render_widget(Paragraph::new(Line::from(row.spans)), line);
            for (x, width, hit) in row.hits {
                let target = Rect::new(area.x.saturating_add(x), y, width, 1);
                screen.hits.push((target.intersection(area), hit));
            }
            let cursor = row.cursor.filter(|column| typing && *column < area.width);
            if let Some(column) = cursor {
                frame.set_cursor_position((area.x + column, y));
            }
        }
    }
}

/// "48,210".
pub(super) fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// "1 file", "48,210 lines".
pub(in crate::lean::tui::render) fn count(number: u64, noun: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{} {noun}{plural}", grouped(number))
}
