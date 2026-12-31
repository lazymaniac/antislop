//! The content of a full-screen panel as scrolled rows, some of which a click
//! can reach. `H` says what the click means there.

use super::super::view::wrap;
use super::super::*;
use std::iter;
use unicode_width::UnicodeWidthStr;

/// Columns between the edge of the screen and a card, and inside of it.
const MARGIN: u16 = 1;
const PADDING: u16 = 2;

pub(super) struct Row<H> {
    spans: Vec<Span<'static>>,
    width: u16,
    /// Clickable columns of this row.
    hits: Vec<(u16, u16, H)>,
    /// The column of the text cursor.
    pub cursor: Option<u16>,
    focused: bool,
    /// The background of the card that holds the row.
    card: Option<Style>,
}

impl<H> Default for Row<H> {
    fn default() -> Self {
        Self {
            spans: Vec::new(),
            width: 0,
            hits: Vec::new(),
            cursor: None,
            focused: false,
            card: None,
        }
    }
}

impl<H> Row<H> {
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

    pub fn button(&mut self, text: impl Into<String>, style: Style, hit: H) {
        let start = self.width;
        self.push(text, style);
        self.hits.push((start, self.width - start, hit));
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    /// Moves the row into a card, right of its margin and padding.
    fn into_card(mut self, card: Style) -> Self {
        let indent = MARGIN + PADDING;
        self.spans
            .insert(0, Span::raw(" ".repeat(usize::from(indent))));
        self.width += indent;
        for (start, _, _) in &mut self.hits {
            *start += indent;
        }
        self.cursor = self.cursor.map(|column| column + indent);
        self.card = Some(card);
        self
    }

    fn draw(&self, frame: &mut Frame, line: Rect) {
        if let Some(card) = self.card {
            let inside = Rect {
                x: line.x + MARGIN.min(line.width),
                width: line.width.saturating_sub(2 * MARGIN),
                ..line
            };
            frame.buffer_mut().set_style(inside, card);
        }
        let spans = Line::from(self.spans.clone());
        frame.render_widget(Paragraph::new(spans), line);
    }
}

/// Which row is drawn first.
pub(super) struct Scroll<'a> {
    pub top: &'a mut usize,
    /// Keep the focused rows in view.
    pub follow: bool,
}

pub(super) struct Rows<H> {
    pub width: usize,
    rows: Vec<Row<H>>,
}

impl<H> Rows<H> {
    pub fn new(width: u16) -> Self {
        Self {
            width: usize::from(width),
            rows: Vec::new(),
        }
    }

    /// The content of a card on a screen `width` columns wide.
    pub fn for_card(width: u16) -> Self {
        Self::new(width.saturating_sub(2 * (MARGIN + PADDING)))
    }

    pub fn push(&mut self, row: Row<H>) {
        self.rows.push(row);
    }

    pub fn gap(&mut self) {
        self.push(Row::default());
    }

    pub fn drop_last(&mut self) {
        self.rows.pop();
    }

    /// Adds `content` on its own background, with a free row around it.
    pub fn card(&mut self, content: Self, card: Style) {
        let content = content.rows.into_iter();
        let framed = iter::once(Row::default())
            .chain(content)
            .chain(iter::once(Row::default()));
        self.rows.extend(framed.map(|row| row.into_card(card)));
    }

    pub fn height(&self) -> u16 {
        self.rows.len() as u16
    }

    /// Text wrapped under an indent.
    pub fn text(&mut self, indent: usize, text: &str, style: Style) {
        for line in wrap(text, self.width.saturating_sub(indent).max(1)) {
            let mut row = Row::default();
            row.push(format!("{}{line}", " ".repeat(indent)), style);
            self.push(row);
        }
    }

    /// Draws the rows from the scroll position and notes what a click can
    /// reach. `typing` shows the text cursor.
    pub fn show(
        self,
        frame: &mut Frame,
        area: Rect,
        hits: &mut Vec<(Rect, H)>,
        scroll: Scroll<'_>,
        typing: bool,
    ) {
        let height = usize::from(area.height);
        let Scroll { top, follow } = scroll;
        if let Some((first, last)) = self.focused_rows().filter(|_| follow) {
            *top = (*top).max((last + 1).saturating_sub(height)).min(first);
        }
        *top = (*top).min(self.rows.len().saturating_sub(height));
        let shown = self.rows.into_iter().skip(*top).take(height);
        for (y, row) in (area.y..).zip(shown) {
            let line = Rect::new(area.x, y, area.width, 1);
            row.draw(frame, line);
            for (x, width, hit) in row.hits {
                let target = Rect::new(area.x.saturating_add(x), y, width, 1);
                hits.push((target.intersection(area), hit));
            }
            let cursor = row.cursor.filter(|column| typing && *column < area.width);
            if let Some(column) = cursor {
                frame.set_cursor_position((area.x + column, y));
            }
        }
    }

    /// A focused field and the menu below it.
    fn focused_rows(&self) -> Option<(usize, usize)> {
        let first = self.rows.iter().position(|row| row.focused)?;
        let last = self.rows.iter().rposition(|row| row.focused)?;
        Some((first, last))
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
