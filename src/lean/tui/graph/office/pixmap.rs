//! Small pixel pictures painted into terminal cells.
//!
//! A cell holds 2x4 pixels but only two colors. `Pixels::Octant` lights each
//! pixel on its own; terminals without the Unicode 16 octants get quadrant
//! blocks, which every monospace font has, at half the vertical resolution.

use super::octants::OCTANTS;
use crate::lean::tui::theme::{Theme, rendering_variable};

/// The variables that Zellij, tmux and screen set for what runs in them.
const MULTIPLEXERS: [&str; 3] = ["ZELLIJ", "TMUX", "STY"];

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
    /// What the user chose in the app, else what suits the terminal.
    pub(in crate::lean::tui::graph) fn of(theme: &Theme) -> Self {
        match theme.fine_pixels {
            Some(true) => Self::Octant,
            Some(false) => Self::Quadrant,
            None => Self::detect(|name| rendering_variable(name)?.into_string().ok()),
        }
    }

    /// Terminals that draw octants themselves, whatever the font.
    /// `ANTISLOP_PIXELS=octant|quadrant` overrides the guess.
    fn detect(variable: impl Fn(&str) -> Option<String>) -> Self {
        match variable("ANTISLOP_PIXELS").as_deref() {
            Some("octant") => return Self::Octant,
            Some("quadrant") => return Self::Quadrant,
            _ => {}
        }
        // A multiplexer keeps the variables of the terminal it was started in,
        // while a phone may be what is attached to it now.
        if MULTIPLEXERS.iter().any(|name| variable(name).is_some()) {
            return Self::Quadrant;
        }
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

/// One painted cell: `glyph` in `fg` over `bg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui::graph) struct Dot {
    pub(in crate::lean::tui::graph) glyph: char,
    pub(in crate::lean::tui::graph) fg: Rgb,
    pub(in crate::lean::tui::graph) bg: Rgb,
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
        // Rows of a cell, its lit pixels marked.
        let shown = |cell: [&str; 4], pixels| {
            dot((0, 0), pixels, |x, y| {
                if cell[y].as_bytes()[x] == b'#' {
                    0xffffff
                } else {
                    0
                }
            })
        };
        assert_eq!(shown(["..", "..", "..", ".."], Pixels::Octant).glyph, ' ');
        let dot = shown(["#.", "..", "..", ".."], Pixels::Octant);
        assert_eq!((dot.fg, dot.bg), (0, 0xffffff));
        assert_eq!(dot.glyph, OCTANTS[0b1111_1110]);
        let dot = shown(["#.", "#.", "..", ".."], Pixels::Quadrant);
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

    #[test]
    fn a_multiplexer_gets_pixels_that_every_attached_terminal_can_show() {
        for multiplexer in MULTIPLEXERS {
            let variable = |choice: Option<&'static str>| {
                move |name: &str| match name {
                    "TERM" => Some("xterm-kitty".to_owned()),
                    "ANTISLOP_PIXELS" => choice.map(str::to_owned),
                    // Zellij numbers its sessions from zero.
                    _ => (name == multiplexer).then(|| "0".to_owned()),
                }
            };
            assert_eq!(Pixels::detect(variable(None)), Pixels::Quadrant);
            assert_eq!(Pixels::detect(variable(Some("octant"))), Pixels::Octant);
        }
    }

    #[test]
    fn the_users_choice_overrides_what_the_terminal_suggests() {
        use crate::lean::tui::theme::PINNED_VARIABLES;
        PINNED_VARIABLES.set(vec![("ANTISLOP_PIXELS", Some("octant"))]);
        let shown = [None, Some(false), Some(true)]
            .map(|fine| Pixels::of(&Theme::new(true, false).with_fine_pixels(fine)));
        PINNED_VARIABLES.take();
        assert_eq!(shown, [Pixels::Octant, Pixels::Quadrant, Pixels::Octant]);
    }
}
