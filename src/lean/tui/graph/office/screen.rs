//! The rest of the screen in the look of the office: the evening goes on
//! behind the header and between the panels, and every panel is a thing in it.
//!
//! The other views draw themselves flat, in the colors of the theme, and know
//! nothing of this. Once a frame is complete, `Scenery::dress` paints the
//! evening where it shows the backdrop, gives each surface an edge that
//! catches the light, and exchanges the colors.

use super::art::{Art, Paint};
use super::pixmap::dot;
use super::*;
use crate::lean::tui::theme::ayu;

/// The edge of a thing towards the light and away from it.
type Rim = (Rgb, Rgb);
const PANEL_RIM: Rim = (0x6a7498, 0x3c4568);
/// The same white as the frame of the room in focus.
const FOCUS_RIM: Rim = (colors::FOCUS, 0xb4c6ff);
const MONITOR_RIM: Rim = (0x9aa4c8, 0x5a6488);
/// The lower edges of what lies on top of everything else.
const FRAME_SHADE: Rgb = 0xc8b890;

const NEON: Rgb = 0x9ff4d8;
/// The face of a key and what is written on it.
const KEY: (Rgb, Rgb) = (0x46528c, 0xffffff);

/// How many cells on each side say what words are written on.
const AROUND: i32 = 6;
/// Words this many cells apart are read as one line.
const GAP: usize = 5;

/// The lit name of the app. A dot is a pixel wide and two high, which even
/// the coarse pixels show. The fine ones leave a gap above it.
const NAME: [&str; 4] = [
    ".##..#..#.###.#..###.#....##..###.",
    "#..#.##.#..#..#.##...#...#..#.#..#",
    "####.#.##..#..#...##.#...#..#.###.",
    "#..#.#..#..#..#.###..###..##..#...",
];
/// Its columns and rows.
const NAME_SIZE: (u16, u16) = (17, 2);
/// Headers narrower than this need the columns for the session.
const NAME_FROM: u16 = 108;

/// `color` of the theme as it is in the evening. The colors of pictures and
/// of CLIs are no colors of the theme and stay as they are.
pub(in crate::lean::tui) fn evening(theme_color: Color) -> Color {
    let rgb = match theme_color {
        ayu::BACKDROP => colors::NIGHT,
        ayu::BG => 0x131934,
        ayu::TERMINAL => 0x070918,
        ayu::WORKBENCH_TAB_BAR => 0x0e1228,
        ayu::PANEL => 0x1a2145,
        ayu::RAISED => 0x262f5c,
        ayu::SELECTION => 0x35417a,
        ayu::FG => 0xe6eafc,
        ayu::DIM => 0xa2acd2,
        ayu::ROUTE => 0x4a5478,
        ayu::BLUE => 0x8cc0ff,
        ayu::GREEN => 0x86f0a8,
        ayu::YELLOW => 0xffc46a,
        ayu::ORANGE => 0xffa060,
        ayu::RED => 0xff8a78,
        ayu::PURPLE => 0xc8a8ff,
        ayu::CYAN => 0x7ff0c8,
        ayu::GOLD => 0xffd060,
        ayu::PINK => 0xff9ab8,
        ayu::DIFF_ADD => 0xb4f4cc,
        ayu::DIFF_ADD_BG => 0x173a44,
        ayu::DIFF_REMOVE => 0xffc4bc,
        ayu::DIFF_REMOVE_BG => 0x43234a,
        other => return other,
    };
    color(rgb)
}

/// How high a surface lies over the evening, which is 0, and its edge.
fn surface(fill: Color) -> Option<(u8, Rim)> {
    match fill {
        ayu::WORKBENCH_TAB_BAR => Some((1, PANEL_RIM)),
        ayu::BG | ayu::PANEL => Some((2, PANEL_RIM)),
        ayu::TERMINAL => Some((2, MONITOR_RIM)),
        ayu::RAISED => Some((3, PANEL_RIM)),
        ayu::SELECTION => Some((3, FOCUS_RIM)),
        _ => None,
    }
}

/// What the flat frame has in a cell.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// Nothing: the evening is seen here.
    Backdrop,
    /// A part of the graph that nobody reads.
    Picture,
    /// A surface with this fill, and whether the cell is blank.
    Surface(Color, bool),
    /// A line that somebody already drew along a surface.
    Line(Color),
    /// Words on the backdrop or the graph.
    Words,
    /// Colors that are none of a surface.
    Other,
    /// Beyond the screen.
    Outside,
}

impl Ground {
    fn of(cell: &ratatui::buffer::Cell, in_picture: bool) -> Self {
        let blank = cell.symbol() == " ";
        let framed = |tone: Color| tone == ayu::FRAME || tone == color(FRAME_SHADE);
        if framed(cell.fg) || framed(cell.bg) {
            return Self::Other;
        }
        match cell.bg {
            ayu::BACKDROP if blank => Self::Backdrop,
            ayu::BACKDROP => Self::Words,
            fill if surface(fill).is_some() && is_line(cell.symbol()) => Self::Line(fill),
            fill if surface(fill).is_some() => Self::Surface(fill, blank),
            _ if in_picture && is_picture(cell.symbol()) => Self::Picture,
            _ if in_picture => Self::Words,
            _ => Self::Other,
        }
    }

    fn level(self) -> u8 {
        match self {
            Self::Surface(fill, _) | Self::Line(fill) => {
                surface(fill).map_or(0, |(level, _)| level)
            }
            _ => 0,
        }
    }
}

/// The graph as it is on screen.
struct Picture {
    area: Rect,
    /// The town around it, over the whole screen.
    town: Town,
}

/// The evening over the whole screen.
struct Town {
    art: Art,
    sky: Sky,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.area.fmt(formatter)
    }
}

impl Town {
    /// `first` is the cell of the sky in the upper left corner of `screen`.
    fn new(screen: Rect, first: (i32, i32), sky: Sky) -> Self {
        let (width, height) = (CELL_W as i32, CELL_H as i32);
        let origin = (first.0 * width, first.1 * height);
        let size = (
            i32::from(screen.width) * width,
            i32::from(screen.height) * height,
        );
        Self {
            art: Art::window(origin, size),
            sky,
        }
    }

    /// The pixel in column `x` and row `y` of the screen.
    fn pixel(&self, x: i32, y: i32) -> Rgb {
        let (left, top) = (self.art.columns().0, self.art.rows().0);
        self.art.get(left + x, top + y).unwrap_or(colors::NIGHT)
    }

    /// One color for a cell that words are written on: that of the largest
    /// thing around it, or the words would stand on patches. The sky has one
    /// for the whole row, and is behind what is too bright to read on.
    fn even(&self, column: u16, row: u16) -> Rgb {
        let (width, height) = (CELL_W as i32, CELL_H as i32);
        let (middle, top) = (i32::from(column) * width, i32::from(row) * height);
        // Beyond the edge of the screen there is nothing to match.
        let from = (middle - AROUND * width).max(0);
        let to = (middle + AROUND * width).min(self.art.width());
        let mut areas: HashMap<Rgb, usize> = HashMap::new();
        for x in from..to {
            for y in top..top + height {
                let pixel = self.pixel(x, y);
                let sky = sky::SKY.contains(&pixel);
                *areas
                    .entry(if sky { sky::SKY[0] } else { pixel })
                    .or_default() += 1;
            }
        }
        let light = |pixel: Rgb| (pixel >> 16) + (pixel >> 8 & 0xff) + (pixel & 0xff);
        areas
            .into_iter()
            .max_by_key(|(pixel, area)| (*area, *pixel))
            .map(|(pixel, _)| pixel)
            .filter(|pixel| *pixel != sky::SKY[0] && light(*pixel) < 0xe0)
            .unwrap_or_else(|| self.sky.plain(self.art.rows().0 + top + height / 2))
    }
}

/// What a frame shows beside its flat surfaces.
#[derive(Debug, Default)]
pub(in crate::lean::tui) struct Scenery {
    picture: Option<Picture>,
    /// Where the lit name of the app hangs.
    name: Option<Rect>,
    /// The hints on screen that begin with the key they name.
    hints: Vec<(Rect, String)>,
}

impl Scenery {
    /// Makes the key that `hint` begins with a cap of a keyboard, unless
    /// something covers the hint in `area` later.
    pub(in crate::lean::tui) fn name_key(&mut self, area: Rect, hint: &str) {
        self.hints.push((area, hint.to_owned()));
    }

    /// The same for the key at the right end of the closed `dock`.
    pub(in crate::lean::tui) fn name_dock_key(&mut self, dock: Rect) {
        const HINT: &str = "i type";
        let (width, row) = (HINT.len() as u16, dock.y + u16::from(dock.height >= 3));
        if let Some(left) = dock.right().checked_sub(width + 2) {
            self.name_key(Rect::new(left, row, width, 1), HINT);
        }
    }

    /// Lets the town around the building in `area` go on over the `screen`.
    pub(in crate::lean::tui) fn show_graph(
        &mut self,
        room: &Room<'_>,
        (screen, area): (Rect, Rect),
        offset: (u16, u16),
    ) {
        if !room.graph.office {
            return;
        }
        let from = |offset: u16, start: u16| i32::from(offset) - i32::from(start);
        let first = (from(offset.0, area.x), from(offset.1, area.y));
        let site = room.site(area.height);
        let mut town = Town::new(screen, first, site.sky);
        site.paint(&mut town.art);
        self.picture = Some(Picture { area, town });
    }

    /// Hangs the lit name of the app over the left end of `header`, if there
    /// is place, and returns the columns it takes with the gap after it.
    pub(in crate::lean::tui) fn hang_name(&mut self, header: Rect, theme: &Theme) -> Option<u16> {
        let fits = header.y > 0 && header.height > 0 && header.width >= NAME_FROM;
        self.name = (theme.office_cards() && fits)
            .then(|| Rect::new(header.x, header.y - 1, NAME_SIZE.0, NAME_SIZE.1));
        self.name.map(|name| name.width + 2)
    }

    /// Dresses a complete frame.
    pub(in crate::lean::tui) fn dress(
        mut self,
        buffer: &mut Buffer,
        view: &View,
        (theme, tick): (&Theme, u64),
    ) {
        let screen = buffer.area;
        for cell in &mut buffer.content {
            // A dialog that has no fill of its own.
            if cell.bg == Color::Reset {
                cell.bg = ayu::PANEL;
            }
        }
        let picture = self.picture.take();
        let area = picture.as_ref().map(|picture| picture.area);
        let mut town = picture.map_or_else(
            || {
                // Only its upper half is seen: what is lower is too bright.
                let size = (screen.width, screen.height.saturating_mul(2));
                let mut town = Town::new(screen, (0, 0), sky_over(view, size, tick));
                town.sky.paint(&mut town.art);
                town
            },
            |picture| picture.town,
        );
        if let Some(name) = self.name {
            let (left, top) = (town.art.columns().0, town.art.rows().0);
            let at = (
                left + i32::from(name.x) * CELL_W as i32,
                top + i32::from(name.y) * CELL_H as i32,
            );
            light_name(&mut town.art, at, (Pixels::of(theme), tick));
        }
        let grounds: Vec<Ground> = (0..screen.height)
            .flat_map(|y| (0..screen.width).map(move |x| (screen.x + x, screen.y + y)))
            .map(|at| {
                Ground::of(
                    &buffer[at],
                    area.is_some_and(|area| area.contains(at.into())),
                )
            })
            .collect();
        for (area, hint) in self.hints {
            cap(buffer, area, &hint);
        }
        backdrop(buffer, &grounds, &town, Pixels::of(theme));
        Edges {
            buffer: &mut *buffer,
            grounds: &grounds,
        }
        .paint();
        for cell in &mut buffer.content {
            cell.fg = evening(cell.fg);
            cell.bg = evening(cell.bg);
        }
    }
}

/// Paints the evening wherever nothing covers the backdrop.
fn backdrop(buffer: &mut Buffer, grounds: &[Ground], town: &Town, pixels: Pixels) {
    let screen = buffer.area;
    let width = usize::from(screen.width);
    for (row, grounds) in (0..screen.height).zip(grounds.chunks(width.max(1))) {
        let worded = grounds.contains(&Ground::Words);
        // Between two words of one line even a town would be noise.
        let word = |column: usize| grounds.get(column) == Some(&Ground::Words);
        let between = |column: usize| {
            let near = |step: usize| {
                let before = (1..=step).any(|back| column >= back && word(column - back));
                before && (1..=GAP + 1 - step).any(|on| word(column + on))
            };
            (1..=GAP).any(near)
        };
        for (column, ground) in (0..screen.width).zip(grounds) {
            let cell = &mut buffer[(screen.x + column, screen.y + row)];
            if cell.bg != ayu::BACKDROP {
                continue;
            }
            if *ground == Ground::Words || between(usize::from(column)) {
                cell.bg = color(town.even(column, row));
                continue;
            }
            let key = cell.symbol() != " ";
            let dot = dot((usize::from(column), usize::from(row)), pixels, |x, y| {
                town.pixel(x as i32, y as i32)
            });
            let night = |pixel: Rgb| sky::SKY.contains(&pixel);
            if key || worded && night(dot.fg) && night(dot.bg) {
                // The edge of a key, or the sky beside words.
                cell.bg = color(town.even(column, row));
                continue;
            }
            let mut encoded = [0; 4];
            cell.set_symbol(dot.glyph.encode_utf8(&mut encoded));
            cell.fg = color(dot.fg);
            cell.bg = color(dot.bg);
        }
    }
}

/// A side of a surface: the way out of it, and the way along it.
#[derive(Clone, Copy)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// Gives every surface an edge towards what lies lower. It goes around the
/// surface where that is free, and else along its own outermost cells. A
/// corner stays open, which rounds it.
struct Edges<'a> {
    buffer: &'a mut Buffer,
    grounds: &'a [Ground],
}

impl Edges<'_> {
    fn paint(mut self) {
        let (width, height) = (
            i32::from(self.buffer.area.width),
            i32::from(self.buffer.area.height),
        );
        for y in 0..height {
            for side in [Side::Top, Side::Bottom] {
                self.along((0..width).map(|x| (x, y)), side);
            }
        }
        for x in 0..width {
            for side in [Side::Left, Side::Right] {
                self.along((0..height).map(|y| (x, y)), side);
            }
        }
    }

    fn ground(&self, (x, y): (i32, i32)) -> Ground {
        let area = self.buffer.area;
        let inside = x >= 0 && y >= 0 && x < i32::from(area.width) && y < i32::from(area.height);
        if inside {
            self.grounds[y as usize * usize::from(area.width) + x as usize]
        } else {
            Ground::Outside
        }
    }

    /// The edges on one `side` of the surfaces that `cells`, a row or a
    /// column of the screen, goes through.
    fn along(&mut self, cells: impl Iterator<Item = (i32, i32)>, side: Side) {
        let mut run: Vec<(i32, i32)> = Vec::new();
        let mut of = None;
        for at in cells {
            // Something with colors of its own lies there, on the surface.
            if of.is_some() && self.ground(at) == Ground::Other {
                continue;
            }
            let edge = self.edge_of(at, side);
            if edge != of {
                self.close(&mut run, of, side);
                of = edge;
            }
            if edge.is_some() {
                run.push(at);
            }
        }
        self.close(&mut run, of, side);
    }

    /// The edge of the surface that ends at `at`, if one does.
    fn edge_of(&self, at: (i32, i32), side: Side) -> Option<Rim> {
        let ground = self.ground(at);
        let Ground::Surface(fill, _) = ground else {
            return None;
        };
        let out = self.ground(side.out(at));
        if matches!(out, Ground::Line(_) | Ground::Outside) || out.level() >= ground.level() {
            return None;
        }
        // A single row is a line of text with a color on a surface, and has
        // the edge of that one.
        let rows: &[i32] = match side {
            Side::Top => &[1],
            Side::Bottom => &[-1],
            Side::Left | Side::Right => &[1, -1],
        };
        let rows = || rows.iter().map(|dy| self.ground((at.0, at.1 + dy)));
        let goes_on = |row: Ground| row == Ground::Other || row.level() >= ground.level();
        if rows().any(goes_on) {
            return surface(fill).map(|(_, rim)| rim);
        }
        rows()
            .find(|row| row.level() > out.level())
            .and_then(|row| match row {
                Ground::Surface(fill, _) | Ground::Line(fill) => Some(surface(fill)?.1),
                _ => None,
            })
    }

    fn close(&mut self, run: &mut Vec<(i32, i32)>, rim: Option<Rim>, side: Side) {
        let cells = std::mem::take(run);
        let Some((lit, dark)) = rim else {
            return;
        };
        let ink = color(match side {
            Side::Top | Side::Left => lit,
            Side::Bottom | Side::Right => dark,
        });
        let free = |ground| {
            matches!(
                ground,
                Ground::Backdrop | Ground::Picture | Ground::Surface(_, true)
            )
        };
        // What has its own colors only interrupts an edge.
        let open = |ground| free(ground) || ground == Ground::Other;
        let (cells, side) = if cells.iter().all(|at| open(self.ground(side.out(*at)))) {
            let around = cells.into_iter().map(|at| side.out(at));
            (around.collect(), side.opposite())
        } else if cells.iter().all(|at| free(self.ground(*at))) {
            (cells, side)
        } else {
            (Vec::new(), side)
        };
        for at in cells {
            if free(self.ground(at)) {
                self.put(at, side, ink);
            }
        }
    }

    /// Colors the outermost pixels of a cell on one `side`.
    fn put(&mut self, (x, y): (i32, i32), side: Side, ink: Color) {
        let area = self.buffer.area;
        let cell = &mut self.buffer[(area.x + x as u16, area.y + y as u16)];
        let ground = cell.bg;
        let (glyph, fg, bg) = match side {
            // The lower part of the cell is what is behind the edge.
            Side::Top => ("▆", ground, ink),
            Side::Bottom => ("▂", ink, ground),
            // Between two surfaces the cell has an edge of each.
            Side::Left if cell.symbol() == "▐" => ("▐", cell.fg, ink),
            Side::Right if cell.symbol() == "▌" => ("▌", cell.fg, ink),
            Side::Left => ("▌", ink, ground),
            Side::Right => ("▐", ink, ground),
        };
        cell.set_symbol(glyph);
        cell.fg = fg;
        cell.bg = bg;
    }
}

impl Side {
    fn out(self, (x, y): (i32, i32)) -> (i32, i32) {
        match self {
            Self::Top => (x, y - 1),
            Self::Bottom => (x, y + 1),
            Self::Left => (x - 1, y),
            Self::Right => (x + 1, y),
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Lights the name of the app, whose upper left corner is at `x` and `y`.
fn light_name(art: &mut Art, (x, top): (i32, i32), (pixels, tick): (Pixels, u64)) {
    let (gap, heights) = match pixels {
        Pixels::Octant => (1, [2, 2, 1, 2]),
        Pixels::Quadrant => (0, [2; 4]),
    };
    let mut y = top + gap;
    let flickers = tick % 130 < 3;
    for (line, height) in NAME.into_iter().zip(heights) {
        for (column, letter) in (0..).zip(line.bytes()) {
            if letter == b'#' {
                let off = flickers && (16..20).contains(&column);
                let color = if off { 0x2f5a58 } else { NEON };
                art.rect(x + column, y, 1, height, color);
            }
        }
        y += height;
    }
}

/// Whether `word` is a key, several of them as in `↑/↓` and `1-3`, or a chord
/// as in `ctrl+x`.
fn is_key(word: &str) -> bool {
    const NAMES: [&str; 10] = [
        "space", "enter", "shift", "ctrl", "alt", "tab", "esc", "del", "pgup", "pgdn",
    ];
    let one =
        |key: &str| key.width() == 1 || NAMES.iter().any(|name| name.eq_ignore_ascii_case(key));
    let some = |keys: &str| {
        let pair = keys.split_once(['+', '-']);
        one(keys) || pair.is_some_and(|(first, last)| one(first) && one(last))
    };
    one(word) || word.split('/').all(some)
}

/// How many cells of a hint are the key it names: words that are keys, up to
/// what the key does.
fn key_width(hint: &str) -> usize {
    let mut end = 0;
    let mut at = 0;
    for word in hint.split(' ') {
        if !is_key(word) {
            break;
        }
        at += word.width();
        end = at;
        at += 1;
    }
    end
}

/// Makes the key that `hint` in `area` begins with a cap of a keyboard.
fn cap(buffer: &mut Buffer, area: Rect, hint: &str) {
    let area = area.intersection(buffer.area);
    if area.is_empty() {
        return;
    }
    let ground = buffer[(area.x, area.y)].bg;
    let shown: String = (area.x..area.right())
        .map(|x| buffer[(x, area.y)].symbol())
        .collect();
    let width = key_width(hint) as u16;
    if width == 0 || shown != hint {
        return;
    }
    let (face, ink) = (color(KEY.0), color(KEY.1));
    for x in area.x..area.x + width {
        let cell = &mut buffer[(x, area.y)];
        cell.fg = ink;
        cell.bg = face;
        cell.modifier.insert(Modifier::BOLD);
    }
    let sides = [(area.x.checked_sub(1), "▐"), (Some(area.x + width), "▌")];
    for (x, half) in sides {
        if let Some(at) = x.map(|x| (x, area.y))
            && let Some(cell) = buffer.cell_mut(at)
            && (cell.bg, cell.symbol()) == (ground, " ")
        {
            cell.set_symbol(half).set_fg(face);
        }
    }
}

/// Whether a cell shows a part of a frame or of a rule.
fn is_line(symbol: &str) -> bool {
    !symbol.is_empty() && "▌▐▀▄▂▆▛▜▙▟▎│─".contains(symbol)
}

/// Whether a cell shows nothing that somebody reads.
fn is_picture(symbol: &str) -> bool {
    let block = |ch: char| matches!(ch, ' ' | '\u{2580}'..='\u{259f}' | '\u{1fb00}'..='\u{1fbff}' | '\u{1cd00}'..='\u{1ceff}');
    symbol.chars().all(block)
}

/// Frames `area` in the cells around it, on top of whatever is there.
pub(in crate::lean::tui) fn frame_dialog(buffer: &mut Buffer, area: Rect) {
    let (lit, dark) = (ayu::FRAME, color(FRAME_SHADE));
    let rows = |x: Option<u16>, glyph: &'static str, ink| {
        (area.y..area.bottom()).filter_map(move |y| Some(((x?, y), glyph, ink)))
    };
    let columns = |y: Option<u16>, glyph: &'static str, ink| {
        (area.x..area.right()).filter_map(move |x| Some(((x, y?), glyph, ink)))
    };
    let sides = rows(area.x.checked_sub(1), "▐", lit)
        .chain(rows(Some(area.right()), "▌", dark))
        .chain(columns(area.y.checked_sub(1), "▂", lit));
    for (at, glyph, ink) in sides {
        if let Some(cell) = buffer.cell_mut(at) {
            cell.set_symbol(glyph).set_fg(ink);
        }
    }
    for x in area.x..area.right() {
        if let Some(cell) = buffer.cell_mut((x, area.bottom())) {
            let ground = cell.bg;
            cell.set_symbol("▆").set_fg(ground).set_bg(dark);
        }
    }
}
