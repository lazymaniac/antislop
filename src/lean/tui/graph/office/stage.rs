//! The part of the building that is on screen, painted back to front as
//! pixels and turned into cells once, with the words on top.

use super::art::{Art, Paint, mix};
use super::pixmap::{CELL_H, CELL_W, Pixels, Rgb, dot};
use super::*;

pub(super) struct Stage {
    /// Pixels of the graph; only those on screen are kept.
    pub(super) art: Art,
    /// The cells that are on screen.
    view: Rect,
    words: Vec<(u16, u16, String, Style)>,
    /// Where somebody speaks already, with the edge of the bubble.
    said: Vec<Rect>,
}

/// What somebody says and where: the first cell of the text and the pixel
/// column of the mouth.
pub(super) struct Bubble {
    pub(super) at: (i32, i32),
    pub(super) mouth: i32,
    pub(super) rows: Vec<String>,
    /// Stands below the words at the right, fainter; empty where there is
    /// nothing to add.
    pub(super) foot: String,
    /// Paper and ink.
    pub(super) colors: (Rgb, Rgb),
    /// How many characters were spoken so far.
    pub(super) spoken: usize,
}

impl Stage {
    pub(super) fn new(canvas: &Canvas) -> Self {
        let view = Rect::new(
            canvas.origin_x,
            canvas.origin_y,
            canvas.width,
            canvas.height,
        );
        let (width, height) = (CELL_W as i32, CELL_H as i32);
        Self {
            art: Art::window(
                (i32::from(view.x) * width, i32::from(view.y) * height),
                (
                    i32::from(view.width) * width,
                    i32::from(view.height) * height,
                ),
            ),
            view,
            words: Vec::new(),
            said: Vec::new(),
        }
    }

    /// Whether any of `rows` rows from `top` is on screen.
    pub(super) fn shows(&self, top: u16, rows: u16) -> bool {
        top < self.view.bottom() && self.view.y < top.saturating_add(rows)
    }

    /// Writes at a cell; words come last, on top of every pixel.
    pub(super) fn write(&mut self, (x, y): (u16, u16), text: impl Into<String>, style: Style) {
        self.words.push((x, y, text.into(), style));
    }

    /// How many rows are free right above `floor`, up to the edge of the
    /// screen, to `kept` and to what others say.
    pub(super) fn free_above(&self, floor: Rect, kept: impl Iterator<Item = Rect>) -> u16 {
        let above = Rect {
            y: self.view.y,
            height: floor.y.saturating_sub(self.view.y),
            ..floor
        };
        let ends = kept
            .chain(self.said.iter().copied())
            .filter(|taken| taken.intersects(above))
            .map(Rect::bottom);
        floor.y.saturating_sub(ends.fold(above.y, u16::max))
    }

    /// Whether somebody's words are over `area`.
    pub(super) fn is_said_over(&self, area: Rect) -> bool {
        self.said.iter().any(|taken| taken.intersects(area))
    }

    /// Says something whole or not at all: a line cut off reads as nonsense,
    /// and so does one behind the words of somebody else.
    pub(super) fn bubble(&mut self, bubble: Bubble) -> bool {
        const NIGHT: Rgb = colors::NIGHT;
        let words = bubble.rows.iter().chain([&bubble.foot]);
        let widest = words.map(|row| row.width()).max().unwrap_or(0) as i32 + 2;
        let rows = bubble.rows.len() as i32 + i32::from(!bubble.foot.is_empty());
        let (Ok(left), Ok(top)) = (u16::try_from(bubble.at.0), u16::try_from(bubble.at.1)) else {
            return false;
        };
        let said = Rect::new(left, top, widest as u16, rows as u16);
        if rows == 0 || self.is_said_over(said) || self.view.intersection(said) != said {
            return false;
        }
        self.said.push(said.outer(Margin::new(1, 1)));
        let (paper, ink) = bubble.colors;
        let (x, y) = (bubble.at.0 * CELL_W as i32, bubble.at.1 * CELL_H as i32);
        let (width, height) = (widest * CELL_W as i32, rows * CELL_H as i32);
        let art = &mut self.art;
        art.rect(x - 2, y - 1, width + 4, height + 2, NIGHT);
        art.rect(x - 1, y - 2, width + 2, height + 4, NIGHT);
        art.rect(x - 1, y - 1, width + 2, height + 2, paper);
        // The tail points at whoever speaks.
        let tail = bubble.mouth.clamp(x + 1, x + width - 8);
        for (step, wide) in [(1, 6), (2, 4), (3, 2)] {
            art.rect(tail - 1, y + height + step, wide + 2, 1, NIGHT);
            art.rect(tail, y + height + step - 1, wide, 1, paper);
        }
        let mut left_to_say = bubble.spoken;
        if !bubble.foot.is_empty() {
            let foot = format!("{:>1$} ", bubble.foot, widest as usize - 1);
            let row = top + bubble.rows.len() as u16;
            self.write((left, row), foot, style(mix(paper, ink, 0.6), paper));
        }
        let ink = style(ink, paper);
        for (row, line) in (top..).zip(bubble.rows) {
            let shown: String = line.graphemes(true).take(left_to_say).collect();
            left_to_say = left_to_say.saturating_sub(line.graphemes(true).count());
            let pad = (widest as usize).saturating_sub(shown.width() + 1);
            self.write((left, row), format!(" {shown}{}", " ".repeat(pad)), ink);
        }
        true
    }

    /// Turns the pixels into cells.
    pub(super) fn show(self, canvas: &mut Canvas, pixels: Pixels) {
        for row in 0..canvas.height {
            for column in 0..canvas.width {
                let (x, y) = (canvas.origin_x + column, canvas.origin_y + row);
                // An expanded card brings its own background.
                let covered = canvas.cell(x, y).is_none_or(|cell| cell.style.bg.is_some());
                if covered {
                    continue;
                }
                let cell = (usize::from(column), usize::from(row));
                let (left, top) = (
                    i32::from(canvas.origin_x) * CELL_W as i32,
                    i32::from(canvas.origin_y) * CELL_H as i32,
                );
                let dot = dot(cell, pixels, |x, y| {
                    let color = self.art.get(left + x as i32, top + y as i32);
                    color.unwrap_or(colors::NIGHT)
                });
                canvas.put(x, y, dot.glyph, style(dot.fg, dot.bg));
            }
        }
        for (x, y, text, style) in self.words {
            canvas.text(x, y, &text, style);
        }
    }
}
