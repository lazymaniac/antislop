//! The visible part of the room as pixels, and what is written on it. It is
//! painted back to front and turned into cells once.

use super::pixmap::{CELL_H, CELL_W, Pixmap, Rgb};
use super::*;

/// `x, y, width, height, color` in pixels, relative to some origin.
pub(super) type Block = (i32, i32, i32, i32, Rgb);

pub(super) struct Stage {
    /// Silhouettes, desk shadows and the selection outline; the graph's lines
    /// run over them.
    pub(super) back: Pixmap,
    /// Desks and people; they hide the lines.
    pub(super) front: Pixmap,
    origin: (i32, i32),
    /// The cells of the room that are on screen.
    view: Rect,
    words: Vec<(i32, i32, String, Style)>,
    bubbles: Vec<Block>,
}

impl Stage {
    pub(super) fn new(canvas: &Canvas) -> Self {
        let size = (usize::from(canvas.width), usize::from(canvas.height));
        Self {
            back: Pixmap::new(size.0, size.1),
            front: Pixmap::new(size.0, size.1),
            origin: (
                i32::from(canvas.origin_x) * CELL_W as i32,
                i32::from(canvas.origin_y) * CELL_H as i32,
            ),
            view: Rect::new(
                canvas.origin_x,
                canvas.origin_y,
                canvas.width,
                canvas.height,
            ),
            words: Vec::new(),
            bubbles: Vec::new(),
        }
    }

    pub(super) fn behind(&mut self, (x, y): (i32, i32), blocks: &[Block]) {
        let at = (x - self.origin.0, y - self.origin.1);
        self.back.blocks(at, blocks);
    }

    pub(super) fn paint(&mut self, (x, y): (i32, i32), blocks: &[Block]) {
        let at = (x - self.origin.0, y - self.origin.1);
        self.front.blocks(at, blocks);
    }

    pub(super) fn pixel(&mut self, x: i32, y: i32, color: Rgb) {
        self.front.set(x - self.origin.0, y - self.origin.1, color);
    }

    /// Writes at a cell; words come last, on top of every pixel.
    pub(super) fn write(&mut self, (x, y): (i32, i32), text: impl Into<String>, style: Style) {
        self.words.push((x, y, text.into(), style));
    }

    /// A comic bubble at a cell, its tail to the speaker on the left. It is
    /// said whole or not at all: a line cut off reads as nonsense.
    pub(super) fn bubble(
        &mut self,
        (x, y): (i32, i32),
        lines: Vec<String>,
        (ink, paper): (Rgb, Rgb),
        prominent: bool,
    ) {
        let widest = lines.iter().map(|line| line.width()).max().unwrap_or(0);
        let (Ok(bx), Ok(by)) = (u16::try_from(x), u16::try_from(y)) else {
            return;
        };
        let said = Rect::new(bx, by, widest as u16 + 2, lines.len() as u16);
        if self.view.intersection(said) != said {
            return;
        }
        let (width, height) = ((widest as i32 + 2) * 2, lines.len() as i32 * 4);
        let (left, top) = (x * 2, y * 4);
        self.bubbles.extend([
            (left, top, width, height, paper),
            (left - 2, top + height - 2, 2, 2, paper),
        ]);
        let mut text_style = style(ink, paper);
        if prominent {
            text_style = text_style.add_modifier(Modifier::BOLD);
        }
        for (row, line) in lines.into_iter().enumerate() {
            self.write((x + 1, y + row as i32), line, text_style);
        }
    }

    /// Turns the pixels into cells; `floor` shows wherever nothing stands.
    pub(super) fn show(
        mut self,
        canvas: &mut Canvas,
        floor: impl Fn(i32, i32) -> Rgb,
        pixels: Pixels,
    ) {
        for bubble in std::mem::take(&mut self.bubbles) {
            self.paint((0, 0), &[bubble]);
        }
        let origin = self.origin;
        for row in 0..usize::from(canvas.height) {
            for column in 0..usize::from(canvas.width) {
                let (x, y) = (
                    canvas.origin_x + column as u16,
                    canvas.origin_y + row as u16,
                );
                let Some(cell) = canvas.cell(x, y) else {
                    continue;
                };
                // An expanded card brings its own background.
                if cell.style.bg.is_some() {
                    continue;
                }
                let floor = |x: usize, y: usize| floor(x as i32 + origin.0, y as i32 + origin.1);
                if !cell.is_blank() && !self.front.is_painted((column, row)) {
                    // The line passes in front of whoever stands there.
                    let at = (column * CELL_W, row * CELL_H + CELL_H / 2);
                    let behind = self.back.get(at.0, at.1);
                    let behind = behind.unwrap_or_else(|| floor(at.0, at.1));
                    cell.style = cell.style.fg(color(colors::CABLE)).bg(color(behind));
                    continue;
                }
                let dot = pixmap::dot((column, row), pixels, |x, y| {
                    let painted = self.front.get(x, y).or_else(|| self.back.get(x, y));
                    painted.unwrap_or_else(|| floor(x, y))
                });
                canvas.put(x, y, dot.glyph, style(dot.fg, dot.bg));
            }
        }
        for (x, y, text, style) in self.words {
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                canvas.text(x, y, &text, style);
            }
        }
    }
}
