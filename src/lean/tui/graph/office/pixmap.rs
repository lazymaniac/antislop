//! Small pixel pictures painted into terminal cells.
//!
//! A cell holds 2x4 pixels but only two colors. `Pixels::Octant` lights each
//! pixel on its own; terminals without the Unicode 16 octants get quadrant
//! blocks, which every monospace font has, at half the vertical resolution.

use super::octants::OCTANTS;

/// Pixels per terminal cell. They are close to square in common fonts.
pub(in crate::lean::tui::graph) const CELL_W: usize = 2;
pub(in crate::lean::tui::graph) const CELL_H: usize = 4;

/// `0xRRGGBB`.
pub(in crate::lean::tui::graph) type Rgb = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui::graph) enum Pixels {
    Octant,
    Quadrant,
}

impl Pixels {
    /// Terminals that draw octants themselves, whatever the font.
    /// `ANTISLOP_PIXELS=octant|quadrant` overrides the guess.
    pub(in crate::lean::tui::graph) fn detect(variable: impl Fn(&str) -> Option<String>) -> Self {
        match variable("ANTISLOP_PIXELS").as_deref() {
            Some("octant") => return Self::Octant,
            Some("quadrant") => return Self::Quadrant,
            _ => {}
        }
        // A multiplexer keeps the variables of the terminal it was started in.
        let term = variable("TERM").unwrap_or_default();
        let program = variable("TERM_PROGRAM").unwrap_or_default();
        if term.contains("kitty") || term.contains("ghostty") || program == "ghostty" {
            Self::Octant
        } else {
            Self::Quadrant
        }
    }

    /// The pixel sets that can only share one color.
    fn groups(self) -> &'static [u8] {
        match self {
            Self::Octant => &[1, 2, 4, 8, 16, 32, 64, 128],
            Self::Quadrant => &[0b0101, 0b1010, 0b0101_0000, 0b1010_0000],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::lean::tui::graph) struct Pixmap {
    width: usize,
    height: usize,
    pixels: Vec<Option<Rgb>>,
}

/// One painted cell: `glyph` in `fg` over `bg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui::graph) struct Dot {
    pub(in crate::lean::tui::graph) glyph: char,
    pub(in crate::lean::tui::graph) fg: Rgb,
    pub(in crate::lean::tui::graph) bg: Rgb,
}

impl Pixmap {
    /// A transparent picture of `columns` x `rows` terminal cells.
    pub(in crate::lean::tui::graph) fn new(columns: usize, rows: usize) -> Self {
        let (width, height) = (columns * CELL_W, rows * CELL_H);
        Self {
            width,
            height,
            pixels: vec![None; width * height],
        }
    }

    pub(super) fn get(&self, x: usize, y: usize) -> Option<Rgb> {
        (x < self.width && y < self.height)
            .then(|| self.pixels[y * self.width + x])
            .flatten()
    }

    /// Pixels outside the picture are dropped, so art may hang over its edge.
    pub(super) fn set(&mut self, x: i32, y: i32, color: Rgb) {
        if let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y))
            && x < self.width
            && y < self.height
        {
            self.pixels[y * self.width + x] = Some(color);
        }
    }

    pub(super) fn rect(&mut self, (x, y): (i32, i32), (w, h): (i32, i32), color: Rgb) {
        for row in y..y + h {
            for column in x..x + w {
                self.set(column, row, color);
            }
        }
    }

    /// Paints `art` with its top-left corner at `(x, y)`; `ink` maps each
    /// letter to a color, and a letter without one stays as it was.
    pub(super) fn stamp(
        &mut self,
        (x, y): (i32, i32),
        art: &[&str],
        ink: impl Fn(u8) -> Option<Rgb>,
    ) {
        for (row, line) in art.iter().enumerate() {
            for (column, letter) in line.bytes().enumerate() {
                if let Some(color) = ink(letter) {
                    self.set(x + column as i32, y + row as i32, color);
                }
            }
        }
    }

    /// Paints rectangles relative to `(x, y)`, the first one at the back.
    pub(super) fn blocks(&mut self, (x, y): (i32, i32), blocks: &[(i32, i32, i32, i32, Rgb)]) {
        for &(left, top, width, height, color) in blocks {
            self.rect((x + left, y + top), (width, height), color);
        }
    }

    /// Whether anything stands in the cell at `(column, row)`.
    pub(super) fn is_painted(&self, (column, row): (usize, usize)) -> bool {
        pixels_of((column, row)).any(|(x, y)| self.get(x, y).is_some())
    }
}

/// The pixels of a cell, row by row.
fn pixels_of((column, row): (usize, usize)) -> impl Iterator<Item = (usize, usize)> {
    (0..CELL_W * CELL_H)
        .map(move |bit| (column * CELL_W + bit % CELL_W, row * CELL_H + bit / CELL_W))
}

/// The cell at `(column, row)` of a picture that has a color everywhere.
pub(super) fn dot(
    cell: (usize, usize),
    pixels: Pixels,
    color: impl Fn(usize, usize) -> Rgb,
) -> Dot {
    let mut colors = [0; CELL_W * CELL_H];
    for (slot, (x, y)) in colors.iter_mut().zip(pixels_of(cell)) {
        *slot = color(x, y);
    }
    encode(&colors, pixels)
}

fn distance(a: Rgb, b: Rgb) -> u32 {
    [16, 8, 0]
        .into_iter()
        .map(|shift| ((a >> shift) & 0xff).abs_diff((b >> shift) & 0xff).pow(2))
        .sum()
}

/// The two colors of the cell, and the split between them, that change its
/// pixels the least. Every painted cell of every frame comes through here, so
/// a color that repeats is compared once.
fn encode(cell: &[Rgb; 8], pixels: Pixels) -> Dot {
    let mut palette = [0; 8];
    let mut colors = 0;
    for &color in cell {
        if !palette[..colors].contains(&color) {
            palette[colors] = color;
            colors += 1;
        }
    }
    let palette = &palette[..colors];
    let plain = Dot {
        glyph: ' ',
        fg: cell[0],
        bg: cell[0],
    };
    if colors == 1 {
        return plain;
    }
    // What painting a whole group in one color changes, for each color.
    let groups = pixels.groups();
    let mut costs = [[0u32; 8]; 8];
    for (costs, &color) in costs.iter_mut().zip(palette) {
        let distances = cell.map(|pixel| distance(pixel, color));
        for (cost, &group) in costs.iter_mut().zip(groups) {
            *cost = (0..8)
                .filter(|bit| group & (1 << bit) != 0)
                .map(|bit| distances[bit])
                .sum();
        }
    }
    let mut best = (u32::MAX, plain);
    for (background, &bg) in palette.iter().enumerate() {
        for (foreground, &fg) in palette.iter().enumerate().skip(background) {
            let (mut bits, mut error) = (0u8, 0u32);
            for (index, &group) in groups.iter().enumerate() {
                let (lit, unlit) = (costs[foreground][index], costs[background][index]);
                if lit < unlit {
                    bits |= group;
                }
                error += lit.min(unlit);
            }
            if error < best.0 {
                let glyph = OCTANTS[usize::from(bits)];
                best = (error, Dot { glyph, fg, bg });
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn octants_light_single_pixels_and_quadrants_fall_back_to_blocks() {
        let mut picture = Pixmap::new(1, 1);
        assert!(!picture.is_painted((0, 0)));
        let shown =
            |picture: &Pixmap, pixels| dot((0, 0), pixels, |x, y| picture.get(x, y).unwrap_or(0));
        assert_eq!(shown(&picture, Pixels::Octant).glyph, ' ');
        picture.set(0, 0, 0xffffff);
        assert!(picture.is_painted((0, 0)));
        let dot = shown(&picture, Pixels::Octant);
        assert_eq!((dot.fg, dot.bg), (0, 0xffffff));
        assert_eq!(dot.glyph, OCTANTS[0b1111_1110]);
        picture.set(0, 1, 0xffffff);
        let dot = shown(&picture, Pixels::Quadrant);
        assert!("▘▟".contains(dot.glyph), "{dot:?}");
    }

    #[test]
    fn every_octant_is_a_distinct_single_column_glyph() {
        let distinct: std::collections::HashSet<char> = OCTANTS.into_iter().collect();
        assert_eq!(distinct.len(), 256);
        assert_eq!((OCTANTS[0], OCTANTS[255]), (' ', '█'));
        for glyph in OCTANTS {
            assert_eq!(unicode_width::UnicodeWidthChar::width(glyph), Some(1));
        }
    }

    #[test]
    fn only_terminals_that_draw_octants_get_them() {
        let with = |name: &'static str, value: &'static str| {
            Pixels::detect(move |key| (key == name).then(|| value.to_owned()))
        };
        assert_eq!(with("TERM", "xterm-kitty"), Pixels::Octant);
        assert_eq!(with("TERM_PROGRAM", "ghostty"), Pixels::Octant);
        assert_eq!(with("TERM", "xterm-256color"), Pixels::Quadrant);
        assert_eq!(with("ANTISLOP_PIXELS", "octant"), Pixels::Octant);
    }
}
