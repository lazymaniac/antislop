//! Office furniture. Everything stands on the floor or hangs from the
//! ceiling of a [`Set`].

use super::art::{Art, Dice, Light, Paint, dither, glow, lit, mix, noise, shaded};
use super::cast::Look;
use super::pixmap::Rgb;
use super::rooms::State;
use super::screens::{self, Act};

pub(super) const WOOD: Rgb = 0xb8743c;
pub(super) const STEEL: Rgb = 0x9aa4c4;
pub(super) const DARK_STEEL: Rgb = 0x4c5478;
pub(super) const INK: Rgb = 0x221c38;
pub(super) const BOOKS: [Rgb; 9] = [
    0xc2453e, 0x3f8fb0, 0xe2a63c, 0x5a9a5e, 0x9a62b8, 0xe8dcc0, 0xd0567e, 0x4c62b0, WOOD,
];
const LAMPLIGHT: [f32; 3] = [1.0, 0.76, 0.45];

/// How a check of the task stands, as the board on the wall shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Note {
    Passed,
    Rejected,
    /// Rejected, and somebody works on it.
    InRepair,
    Open,
}

/// What the board on the wall says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct Board {
    pub(super) notes: Vec<Note>,
    pub(super) round: u64,
    /// How many tasks of the plan are done, and how many there are.
    pub(super) tasks: (usize, usize),
}

/// A room under construction: the picture, its lamps and what goes on in it.
pub(super) struct Set<'a> {
    pub(super) art: Art,
    pub(super) lights: Vec<Light>,
    pub(super) board: &'a Board,
    pub(super) width: i32,
    pub(super) height: i32,
    /// The row where the wall meets the floor.
    pub(super) floor: i32,
    pub(super) tick: i32,
    pub(super) seed: i32,
    /// Somebody is here: lamps are lit and screens show work.
    pub(super) live: bool,
    pub(super) act: Act,
    pub(super) state: State,
    pub(super) agent: &'static Look,
    /// Nothing has come from the agent for long.
    pub(super) drowsy: bool,
    /// Where the agent sits.
    pub(super) spot: i32,
    /// The thing that burns when the work fails.
    pub(super) hot: (i32, i32),
    /// The color of the floor, for its front below the room.
    pub(super) front: Rgb,
}

impl Paint for Set<'_> {
    fn set(&mut self, x: i32, y: i32, color: Rgb) {
        self.art.set(x, y, color);
    }

    fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        self.art.rect(x, y, width, height, color);
    }
}

/// What a wall is made of besides its color.
#[derive(Clone, Copy)]
pub(super) struct Wall {
    pub(super) stripes: i32,
    pub(super) panels: i32,
    pub(super) brick: bool,
    pub(super) tiles: bool,
    /// The lower part: its height and color.
    pub(super) low: Option<(i32, Rgb)>,
    pub(super) ceiling: Rgb,
    /// How bright the ceiling lights are.
    pub(super) glare: f32,
}

pub(super) const PLAIN: Wall = Wall {
    stripes: 0,
    panels: 0,
    brick: false,
    tiles: false,
    low: None,
    ceiling: 0x5a6080,
    glare: 0.28,
};

pub(super) enum Ground {
    Planks,
    Carpet(Rgb),
    Checks(Rgb),
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub(super) panes: i32,
    /// Where the middle bar is, as a share of the height.
    pub(super) bar: Option<f32>,
    pub(super) frame: Rgb,
    pub(super) moon: bool,
    pub(super) rain: bool,
    /// The share a blind covers.
    pub(super) blind: f32,
    pub(super) sky: &'static [Rgb],
}

pub(super) const WINDOW: Window = Window {
    panes: 2,
    bar: None,
    frame: 0xd8dce8,
    moon: false,
    rain: false,
    blind: 0.0,
    sky: &[0x1e2450, 0x3a2f6e, 0x7a4478, 0xc86a68],
};

#[derive(Clone, Copy)]
pub(super) struct Desk {
    pub(super) height: i32,
    pub(super) legs: Option<Rgb>,
    pub(super) lift: bool,
    pub(super) drawers: bool,
}

pub(super) const DESK: Desk = Desk {
    height: 12,
    legs: None,
    lift: false,
    drawers: true,
};

#[derive(Clone, Copy)]
pub(super) enum Plant {
    Bush,
    Palm,
    Cactus,
}

impl Set<'_> {
    pub(super) fn light(&mut self, light: Light) {
        self.lights.push(light);
    }

    /// A lamp or display that only glows while somebody works here.
    pub(super) fn while_live(&self, color: Rgb) -> Rgb {
        if self.live { glow(color) } else { color }
    }

    /// One of two strengths: with somebody here, and without.
    pub(super) fn power(&self, live: f32, empty: f32) -> f32 {
        if self.live { live } else { empty }
    }

    pub(super) fn wall(&mut self, color: Rgb, wall: Wall) {
        let (width, floor) = (self.width, self.floor);
        self.rect(0, 0, width, floor, color);
        if wall.stripes > 0 {
            for x in (3..width).step_by(wall.stripes as usize) {
                self.rect(x, 3, 2, floor - 3, mix(color, 0xffffff, 0.08));
            }
        }
        if wall.brick {
            for (row, y) in (0..).zip((4..floor).step_by(4)) {
                let shift = if row % 2 == 1 { 4 } else { 0 };
                self.rect(0, y, width, 1, shaded(color, 0.24));
                for x in ((7 - shift)..width).step_by(8) {
                    self.rect(x, y - 3, 1, 3, shaded(color, 0.16));
                }
                for x in (((row * 29) % 41 + 2)..width).step_by(41) {
                    self.rect(x - x % 8 + shift, y - 3, 7, 3, mix(color, 0xffc890, 0.15));
                }
            }
        }
        if wall.panels > 0 {
            for x in (0..width).step_by(wall.panels as usize) {
                self.rect(x, 3, 1, floor - 3, shaded(color, 0.2));
                self.rect(x + 1, 3, 1, floor - 3, mix(color, 0xffffff, 0.1));
            }
        }
        if let Some((height, low)) = wall.low {
            self.rect(0, floor - height, width, height, low);
            self.rect(0, floor - height, width, 1, lit(low, 0.35));
        }
        if wall.tiles {
            let gap = mix(color, 0xffffff, 0.15);
            for y in (5..floor).step_by(5) {
                self.rect(0, y, width, 1, gap);
            }
            for x in (4..width).step_by(6) {
                self.rect(x, 3, 1, floor - 3, gap);
            }
        }
        self.ceiling(wall);
        let skirting = shaded(wall.low.map_or(color, |(_, low)| low), 0.45);
        self.rect(0, floor - 2, width, 2, skirting);
    }

    /// A grid of panels, every other one a light.
    fn ceiling(&mut self, wall: Wall) {
        let width = self.width;
        self.rect(0, 0, width, 3, wall.ceiling);
        self.rect(0, 2, width, 1, shaded(wall.ceiling, 0.5));
        for x in (9..width).step_by(20) {
            self.rect(x, 0, 1, 2, shaded(wall.ceiling, 0.35));
        }
        for x in (12..width).step_by(40) {
            let color = if self.live { glow(0xf4f0e0) } else { 0x8a90b0 };
            self.rect(x, 0, 14, 2, color);
            if self.live {
                self.light(Light::round(
                    (x + 7, 0),
                    (30, 26),
                    [0.8, 0.82, 0.9],
                    wall.glare,
                ));
            }
        }
    }

    pub(super) fn ground(&mut self, color: Rgb, ground: Ground) {
        let (width, floor, height) = (self.width, self.floor, self.height);
        self.front = color;
        self.rect(0, floor, width, height - floor, color);
        match ground {
            Ground::Checks(other) => {
                for y in floor..height {
                    for x in 0..width {
                        let column = (2 * x + 3 * (y - floor)) / 16;
                        if (column + (y - floor) * 2 / 5) % 2 == 1 {
                            self.set(x, y, other);
                        }
                    }
                }
            }
            Ground::Carpet(other) => {
                for x in (0..width).step_by(12) {
                    self.rect(x, floor + 1, 6, 4, other);
                }
            }
            Ground::Planks => {
                for (row, y) in (0..).zip((floor + 2..height).step_by(2)) {
                    self.rect(0, y, width, 1, shaded(color, 0.13));
                    for x in (((row * 23) % 29)..width).step_by(29) {
                        self.set(x, y - 1, shaded(color, 0.25));
                    }
                }
            }
        }
        self.rect(0, floor, width, 1, shaded(color, 0.38));
    }

    /// The shadow of a thing `width` pixels wide.
    pub(super) fn shadow(&mut self, x: i32, width: i32) {
        for (y, inset) in [(self.floor + 1, 0), (self.floor + 2, 1)] {
            for x in x + inset..x + width - inset {
                if let Some(color) = self.art.get(x, y) {
                    self.set(x, y, shaded(color, 0.5));
                }
            }
        }
    }

    pub(super) fn window(&mut self, x: i32, y: i32, width: i32, height: i32, look: Window) {
        let frame = look.frame;
        self.rect(x - 2, y - 2, width + 4, height + 4, shaded(frame, 0.4));
        self.rect(x - 1, y - 1, width + 2, height + 2, frame);
        self.outside((x, y), (width, height), look);
        for pane in 1..look.panes {
            let at = (width as f32 * pane as f32 / look.panes as f32).round() as i32;
            self.rect(x + at, y, 1, height, frame);
        }
        if let Some(bar) = look.bar {
            self.rect(x, y + (height as f32 * bar).round() as i32, width, 1, frame);
        }
        self.line((x + 3, y + height - 3), (x + 9, y + 2), glow(0x8a90c8), 1);
        for row in (0..(height as f32 * look.blind).ceil() as i32).step_by(2) {
            self.rect(x, y + row, width, 1, 0xc8ccd8);
            self.rect(x, y + row + 1, width, 1, 0x8a90a8);
        }
        self.rect(x - 3, y + height + 1, width + 6, 2, lit(frame, 0.3));
        self.rect(x - 3, y + height + 2, width + 6, 1, shaded(frame, 0.3));
    }

    /// The city behind a window, in the evening.
    fn outside(&mut self, (x, y): (i32, i32), (width, height): (i32, i32), look: Window) {
        let mut dice = Dice::new(self.seed + x);
        let last = look.sky.len() - 1;
        for row in 0..height {
            let at = row as f32 / height as f32 * last as f32;
            for column in 0..width {
                let next = at.fract() > dither(column, row) * 0.5 + 0.25;
                let color = look.sky[(at as usize + usize::from(next)).min(last)];
                self.set(x + column, y + row, glow(color));
            }
        }
        if look.moon {
            self.disc(x + width - 7, y + 5, 3, 3, glow(0xfff0c8));
            self.set(x + width - 8, y + 4, glow(0xe0d0a8));
            self.set(x + width - 6, y + 6, glow(0xe0d0a8));
        }
        let mut left = 0;
        while left < width {
            let house = 4 + dice.below(5);
            let tall = 3 + dice.below(height / 2);
            let top = y + height - tall;
            self.rect(x + left, top, house.min(width - left), tall, glow(0x1c1a40));
            self.rect(x + left, top, 1, tall, glow(0x2c2a58));
            for row in (top + 1..y + height - 1).step_by(2) {
                for column in (1..house - 1).step_by(2) {
                    if dice.roll() < 0.42 && left + column < width {
                        let lit = noise(column * row + left + self.tick / 90) % 6 != 0;
                        let color = if lit { 0xffc870 } else { 0x4a4878 };
                        self.set(x + left + column, row, glow(color));
                    }
                }
            }
            left += house;
        }
        if look.rain {
            for _ in 0..width / 3 {
                let column = dice.below(width);
                let row = (dice.below(height) + self.tick * 2) % height;
                self.rect(x + column, y + row, 1, 2, glow(0x9fb4e8));
            }
        }
        let power = self.power(0.45, 0.8);
        self.light(Light::round(
            (x + width / 2, y + height / 2),
            (width * 11 / 10, height * 9 / 5),
            [0.38, 0.34, 0.66],
            power,
        ));
    }

    /// The desk lamp, the light of somebody at work. It leans to the right
    /// when `right`.
    pub(super) fn desk_lamp(&mut self, x: i32, y: i32, right: bool, color: Rgb) {
        let side = if right { 1 } else { -1 };
        self.rect(x - 2, y - 1, 6, 1, shaded(color, 0.4));
        self.rect(x, y - 2, 2, 1, color);
        self.line((x, y - 3), (x - side * 3, y - 8), STEEL, 1);
        self.line((x + 1, y - 3), (x - side * 3 + 1, y - 8), DARK_STEEL, 1);
        self.line((x - side * 3, y - 8), (x + side * 2, y - 13), STEEL, 1);
        self.rect(x - side * 3, y - 9, 2, 2, 0xe8ecf4);
        let head = x + side * 3;
        self.rect(head - 1, y - 15, 4, 2, color);
        self.rect(head - 2, y - 13, 6, 1, color);
        self.rect(head - 3, y - 12, 8, 1, shaded(color, 0.2));
        self.rect(head - 1, y - 15, 1, 2, lit(color, 0.5));
        let bulb = if self.live { glow(0xfff6d0) } else { 0x8a86a0 };
        self.rect(head - 2, y - 11, 6, 1, bulb);
        if self.live {
            let at = (head + 1, y - 12);
            self.light(Light::beam(at, 30, (4.0, 1.05), [1.05, 0.78, 0.42], 0.95));
            let around = (head + 1, y - 9);
            self.light(Light::round(around, (34, 22), [1.0, 0.7, 0.36], 0.42));
        }
    }

    /// A lamp that hangs `length` pixels below the ceiling.
    pub(super) fn pendant(&mut self, x: i32, length: i32, color: Rgb, power: f32) {
        self.rect(x, 2, 1, length - 2, INK);
        self.rect(x - 1, length, 3, 1, lit(color, 0.3));
        self.rect(x - 3, length + 1, 7, 1, color);
        self.rect(x - 4, length + 2, 9, 1, color);
        self.rect(x - 5, length + 3, 11, 1, shaded(color, 0.3));
        let bulb = if self.live { glow(0xfff2c4) } else { 0x8a86a0 };
        self.rect(x - 3, length + 4, 7, 1, bulb);
        if self.live {
            let reach = self.height;
            self.light(Light::beam(
                (x, length + 3),
                reach,
                (6.0, 0.9),
                LAMPLIGHT,
                power,
            ));
            self.light(Light::round((x, length + 4), (20, 14), LAMPLIGHT, 0.3));
        }
    }

    /// A desk; returns the row its top is on.
    pub(super) fn desk(&mut self, x: i32, width: i32, color: Rgb, desk: Desk) -> i32 {
        let height = desk.height;
        let y = self.floor + 2 - height;
        self.shadow(x - 1, width + 2);
        let right = x + width;
        if desk.lift {
            self.rect(x + 5, y + 2, 3, height - 2, STEEL);
            self.rect(x + 5, y + 2, 1, height - 2, 0xe0e4f0);
            self.rect(right - 8, y + 2, 3, height - 2, STEEL);
            self.rect(x + 2, y + height, 9, 1, DARK_STEEL);
            self.rect(right - 11, y + height, 9, 1, DARK_STEEL);
        } else {
            let legs = desk.legs.unwrap_or(shaded(color, 0.4));
            self.rect(x + 1, y + 2, 2, height - 1, legs);
            self.rect(right - 3, y + 2, 2, height - 1, legs);
            if desk.drawers {
                let left = right - 13;
                self.rect(left, y + 3, 11, height - 3, shaded(color, 0.2));
                for top in [y + 4, y + 8] {
                    self.rect(left + 1, top, 9, 3, lit(color, 0.06));
                    self.rect(left + 4, top + 1, 3, 1, 0xf0d090);
                }
            }
        }
        self.slab(
            (x - 1, y),
            width + 2,
            color,
            lit(color, 0.5),
            shaded(color, 0.5),
        );
        y
    }

    /// A table top, three pixels thick.
    fn slab(&mut self, (x, y): (i32, i32), width: i32, color: Rgb, top: Rgb, below: Rgb) {
        self.rect(x, y, width, 1, top);
        self.rect(x, y + 1, width, 1, color);
        self.rect(x, y + 2, width, 1, below);
    }

    pub(super) fn screen(&mut self, x: i32, y: i32, width: i32, height: i32, act: Act) {
        screens::show(
            &mut self.art,
            (x, y),
            (width, height),
            act,
            self.tick,
            self.seed,
        );
        let color = match act {
            Act::Read | Act::Browse => [0.8, 0.85, 1.0],
            Act::Fail => [1.2, 0.3, 0.3],
            _ => [0.4, 0.62, 1.0],
        };
        let power = self.power(0.6, 0.3);
        self.light(Light::round(
            (x + width / 2, y + height / 2),
            (26, 18),
            color,
            power,
        ));
    }

    /// The monitor of the agent.
    pub(super) fn monitor(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.monitor_showing((x, y), width, height, self.act);
    }

    pub(super) fn monitor_showing(
        &mut self,
        (x, y): (i32, i32),
        width: i32,
        height: i32,
        act: Act,
    ) {
        const CASE: Rgb = 0x2c3050;
        self.rect(x + width / 2 - 4, y - 1, 9, 1, STEEL);
        self.rect(x + width / 2 - 1, y - 4, 3, 3, DARK_STEEL);
        self.rect(x - 1, y - height - 5, width + 2, height + 2, CASE);
        self.rect(x - 1, y - height - 5, width + 2, 1, 0x6a72a0);
        self.rect(x - 1, y - 4, width + 2, 1, shaded(CASE, 0.4));
        self.screen(x, y - height - 4, width, height, act);
    }

    pub(super) fn keyboard(&mut self, x: i32, y: i32, width: i32) {
        self.rect(x, y - 1, width, 1, 0xd8dce8);
        if self.live && self.act == Act::Edit {
            let key = noise(self.tick >> 1) % (width - 2);
            self.set(x + 1 + key, y - 1, glow(0x7fe0ff));
        }
        self.rect(x + width + 2, y - 1, 2, 1, 0xf0f0f4);
    }

    pub(super) fn laptop(&mut self, x: i32, y: i32) {
        self.rect(x, y - 1, 16, 1, 0xd0d4e0);
        self.rect(x + 2, y - 11, 15, 10, 0x6a72a0);
        self.rect(x + 2, y - 11, 15, 1, 0xb0b8d8);
        self.screen(x + 3, y - 10, 13, 8, self.act);
    }

    pub(super) fn chair(&mut self, x: i32, color: Rgb) {
        let y = self.floor + 3;
        self.rect(x - 1, y - 21, 4, 13, color);
        self.rect(x - 1, y - 21, 1, 13, lit(color, 0.3));
        self.rect(x - 1, y - 22, 3, 1, lit(color, 0.3));
        self.rect(x, y - 8, 13, 3, color);
        self.rect(x, y - 8, 13, 1, lit(color, 0.2));
        self.rect(x + 5, y - 5, 2, 4, DARK_STEEL);
        self.rect(x + 1, y - 2, 10, 1, DARK_STEEL);
        self.rect(x + 1, y - 1, 2, 1, INK);
        self.rect(x + 9, y - 1, 2, 1, INK);
    }

    /// The board on the wall: a note for each check, a stroke for each round.
    pub(super) fn board(&mut self, x: i32, y: i32) {
        const WIDTH: i32 = 27;
        const ACROSS: i32 = 4;
        self.rect(x - 1, y - 1, WIDTH + 2, 19, 0x7a80a0);
        self.rect(x, y, WIDTH, 17, 0xf0f2f6);
        self.rect(x, y, WIDTH, 1, 0xffffff);
        self.rect(x - 1, y + 17, WIDTH + 2, 1, 0x5a6080);
        self.rect(x + WIDTH - 9, y + 16, 4, 1, 0xd8433e);
        self.rect(x + WIDTH - 4, y + 16, 3, 1, 0x3f6ab8);
        let blinks = (self.tick >> 2) % 2 == 1;
        let board = self.board;
        for (index, note) in (0..).zip(board.notes.iter().take(8)) {
            let left = x + 2 + index % ACROSS * 6;
            let top = y + 2 + index / ACROSS * 6;
            let paper = match note {
                Note::Passed => 0x5fc878,
                Note::Rejected => 0xf0604f,
                Note::InRepair if blinks => 0xffc83c,
                Note::InRepair => 0xffe080,
                Note::Open => 0xa4aed0,
            };
            self.rect(left, top, 5, 5, paper);
            self.rect(left, top + 4, 5, 1, shaded(paper, 0.18));
            match note {
                Note::Passed => {
                    for (column, row) in [(1, 2), (2, 3), (3, 1), (3, 2)] {
                        self.set(left + column, top + row, 0xffffff);
                    }
                }
                Note::Rejected | Note::InRepair => {
                    let ink = if *note == Note::InRepair {
                        0x8a5a1c
                    } else {
                        0xffffff
                    };
                    self.rect(left + 2, top + 1, 1, 2, ink);
                    self.set(left + 2, top + 3, ink);
                }
                Note::Open => {}
            }
        }
        let notes = board.notes.len().min(8) as i32;
        let start = x + 2 + (notes - ACROSS).max(0) * 6 + i32::from(notes > ACROSS);
        for stroke in 0..board.round.min(if notes > 7 { 0 } else { 10 }) as i32 {
            let left = start + stroke * 2 + stroke / 5 * 2;
            if left >= x + WIDTH {
                break;
            }
            if stroke % 5 == 4 {
                self.line((left - 8, y + 15), (left, y + 12), 0x3a4a80, 1);
            } else {
                self.rect(left, y + 12, 1, 4, 0x3a4a80);
            }
        }
        let power = self.power(0.24, 0.1);
        self.light(Light::round(
            (x + 13, y + 2),
            (22, 18),
            [0.7, 0.72, 0.8],
            power,
        ));
    }

    /// Shelves `gap` pixels apart with books and the odd souvenir.
    pub(super) fn shelf(
        &mut self,
        (x, y): (i32, i32),
        (width, height): (i32, i32),
        gap: i32,
        color: Rgb,
    ) {
        let mut dice = Dice::new(self.seed * 7 + x);
        self.rect(x, y, width, height, shaded(color, 0.55));
        for board in (y + gap - 1..=y + height).step_by(gap as usize) {
            let mut at = x + 2;
            while at < x + width - 3 {
                let kind = dice.roll();
                if kind < 0.1 {
                    at += 3;
                } else if kind < 0.24 && at < x + width - 9 {
                    self.souvenir(at, board, dice.below(4));
                    at += 7;
                } else {
                    let thick = 2 + i32::from(dice.roll() < 0.35);
                    let tall = (6 + dice.below(3)).min(gap - 3);
                    let cover = BOOKS[dice.below(BOOKS.len() as i32) as usize];
                    self.rect(at, board - tall, thick, tall, cover);
                    self.rect(at, board - tall, 1, tall, lit(cover, 0.22));
                    self.rect(at, board - tall + 2, thick, 1, lit(cover, 0.6));
                    at += thick;
                }
            }
            self.rect(x, board, width, 1, lit(color, 0.3));
            self.rect(x, board + 1, width, 1, shaded(color, 0.3));
        }
        self.rect(x, y, 2, height, color);
        self.rect(x + width - 2, y, 2, height, shaded(color, 0.2));
        self.rect(x - 1, y - 1, width + 2, 2, lit(color, 0.25));
    }

    fn souvenir(&mut self, x: i32, y: i32, kind: i32) {
        match kind {
            0 => {
                self.rect(x, y - 5, 5, 5, 0xe2a63c);
                self.rect(x + 1, y - 7, 3, 2, 0xfff0c8);
            }
            1 => {
                self.rect(x + 1, y - 3, 4, 3, 0xc2453e);
                self.rect(x, y - 6, 2, 3, 0x5a9a5e);
                self.rect(x + 3, y - 7, 2, 4, 0x7ac060);
            }
            2 => self.disc(x + 2, y - 3, 2, 2, 0x52c8c0),
            _ => {
                self.rect(x, y - 6, 6, 6, 0xf0ead8);
                self.rect(x + 1, y - 5, 4, 3, 0x7fb0d8);
            }
        }
    }

    pub(super) fn plant(&mut self, x: i32, y: i32, kind: Plant, color: Rgb) {
        let dark = mix(color, 0x142a4a, 0.42);
        let light = mix(color, 0xf6f0a0, 0.4);
        let sway = ((self.tick + x) >> 4) % 2;
        let pot = match kind {
            Plant::Bush => {
                for (dx, dy) in [(-7, -12), (-4, -18), (4, -19), (8, -13), (0, -23)] {
                    let sway = if dy < -17 { sway } else { 0 };
                    self.line((x, y - 7), (x + dx, y + dy), dark, 1);
                    self.disc(x + dx + sway, y + dy, 3, 2, color);
                    self.rect(x + dx - 2 + sway, y + dy - 2, 4, 1, light);
                    self.rect(x + dx - 1 + sway, y + dy, 3, 1, dark);
                }
                0xc8643c
            }
            Plant::Palm => {
                for (dx, dy) in [(-9, -10), (-7, -17), (-2, -22), (5, -20), (9, -12)] {
                    self.line((x, y - 7), (x + dx, y + dy), color, 2);
                    self.line((x + 1, y - 8), (x + dx + 1, y + dy + 2), dark, 1);
                    self.rect(x + dx, y + dy, 2, 1, light);
                }
                0xe8e4dc
            }
            Plant::Cactus => {
                self.rect(x - 3, y - 18, 6, 13, color);
                self.rect(x - 3, y - 18, 1, 13, light);
                self.rect(x + 2, y - 17, 1, 12, dark);
                self.rect(x, y - 16, 1, 10, dark);
                self.rect(x - 7, y - 14, 2, 6, color);
                self.rect(x - 6, y - 9, 3, 2, dark);
                self.rect(x + 6, y - 15, 2, 6, color);
                self.rect(x + 3, y - 10, 4, 2, dark);
                self.rect(x - 2, y - 20, 4, 2, 0xf08ab0);
                0xc8643c
            }
        };
        self.rect(x - 4, y - 6, 9, 6, pot);
        self.rect(x - 5, y - 7, 11, 2, lit(pot, 0.3));
        self.rect(x + 3, y - 4, 2, 4, shaded(pot, 0.3));
    }

    pub(super) fn hanging_plant(&mut self, x: i32, length: i32, color: Rgb) {
        let dark = mix(color, 0x142a4a, 0.4);
        let light = mix(color, 0xf6f0a0, 0.35);
        self.rect(x - 3, 2, 1, length, 0xd8c8a8);
        self.rect(x + 3, 2, 1, length, 0xd8c8a8);
        self.rect(x - 4, length, 9, 3, 0xe8dcc0);
        self.rect(x - 4, length + 2, 9, 1, 0xb8a080);
        for vine in (-5..=5).step_by(2) {
            let long = 3 + noise(x * 5 + vine) % 8;
            for leaf in 0..long {
                let sways = (leaf + (self.tick >> 4)) % 5 == 0;
                let leaf_color = if leaf % 3 == 0 { dark } else { color };
                let left = x + vine + i32::from(sways);
                self.set(left, length + 1 + leaf, leaf_color);
            }
            self.set(x + vine, length + long, light);
        }
        self.rect(x - 4, length - 2, 3, 2, color);
        self.rect(x, length - 3, 3, 3, light);
        self.rect(x + 3, length - 1, 2, 1, dark);
    }

    /// The frame of a picture; the picture itself begins a pixel further in.
    pub(super) fn frame(&mut self, x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
        self.rect(x, y, width, height, 0x3a3450);
        self.rect(x, y, width, 1, lit(0x3a3450, 0.3));
        self.rect(x + 1, y + 1, width - 2, height - 2, 0xf3ead6);
        (x + 1, y + 1)
    }

    pub(super) fn rug(&mut self, x: i32, width: i32, color: Rgb) {
        let y = self.floor + 1;
        self.rect(x, y, width, 4, color);
        self.rect(x + 1, y + 1, width - 2, 1, lit(color, 0.4));
        self.rect(x + 2, y + 3, width - 4, 1, shaded(color, 0.25));
        for row in [0, 2] {
            self.set(x - 1, y + row, lit(color, 0.6));
            self.set(x + width, y + row, lit(color, 0.6));
        }
    }

    /// A mug, which steams while somebody is here.
    pub(super) fn mug(&mut self, x: i32, y: i32, color: Rgb) {
        self.rect(x, y - 5, 5, 5, color);
        self.rect(x, y - 5, 1, 5, lit(color, 0.5));
        self.rect(x + 5, y - 4, 1, 3, color);
        self.rect(x + 1, y - 5, 3, 1, 0x6b3b2a);
        if self.live {
            let curl = (self.tick >> 2) % 4;
            self.set(x + 1 + (curl >> 1), y - 7 - curl % 2, 0xf0ecf8);
            self.set(x + 3 - (curl >> 1), y - 9 - curl % 2, 0xc0b8d8);
        }
    }

    /// The empty mugs of the rounds so far.
    pub(super) fn mugs(&mut self, x: i32, y: i32) {
        const COLORS: [Rgb; 4] = [0xf0ead8, 0x7fb0d8, 0xf0a08a, 0xffd87a];
        let round = self.board.round.min(4) as usize;
        for (index, color) in (0..).zip(COLORS.into_iter().take(round)) {
            let (left, top) = (x + index % 2, y - 5 - index * 4);
            self.rect(left, top, 5, 5, color);
            self.rect(left + 5, top + 1, 1, 3, color);
            self.rect(left, top + 4, 5, 1, shaded(color, 0.25));
        }
    }

    pub(super) fn clock(&mut self, x: i32, y: i32) {
        self.disc(x, y, 4, 4, 0x2c3050);
        self.disc(x, y, 3, 3, 0xf6f4ec);
        self.rect(x, y - 2, 1, 3, INK);
        let (sine, cosine) = (self.tick as f32 / 40.0).sin_cos();
        let hand = (
            x + (cosine * 2.0).round() as i32,
            y + (sine * 2.0).round() as i32,
        );
        self.line((x, y), hand, 0xd8433e, 1);
    }

    pub(super) fn crate_box(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        self.boxed(x, y - height, width, height, color);
        self.rect(x + width / 2 - 2, y - height, 4, height, lit(color, 0.3));
        self.rect(x + 2, y - 3, 3, 1, shaded(color, 0.4));
    }

    pub(super) fn door(&mut self, x: i32, color: Rgb) {
        let y = self.floor;
        self.rect(x - 1, y - 29, 17, 29, shaded(color, 0.5));
        self.rect(x, y - 28, 15, 28, color);
        self.rect(x, y - 28, 1, 28, lit(color, 0.3));
        self.rect(x + 3, y - 25, 9, 13, 0x8ab8d8);
        self.line((x + 4, y - 14), (x + 10, y - 24), 0xd0ecff, 1);
        self.rect(x + 11, y - 10, 2, 2, 0xf0d090);
        self.rect(x + 3, y - 7, 9, 4, shaded(color, 0.2));
    }

    pub(super) fn water_cooler(&mut self, x: i32) {
        let y = self.floor + 2;
        self.shadow(x, 10);
        self.rect(x + 1, y - 24, 7, 9, 0x7fc8f0);
        self.rect(x + 1, y - 24, 1, 9, 0xd8f4ff);
        self.rect(x + 7, y - 24, 1, 9, 0x4a90c0);
        self.rect(x + 2, y - 25, 5, 1, 0xb8e4ff);
        let bubble = (self.tick >> 1) % 14;
        if bubble < 6 {
            self.set(x + 4, y - 17 - bubble, 0xffffff);
        }
        self.rect(x, y - 15, 9, 15, 0xe4e8f0);
        self.rect(x + 8, y - 15, 1, 15, 0xa8b0c8);
        self.rect(x + 2, y - 12, 2, 2, 0x4a90f0);
        self.rect(x + 5, y - 12, 2, 2, 0xf05a4a);
        self.rect(x + 2, y - 8, 5, 3, 0x5a6080);
    }

    pub(super) fn printer(&mut self, x: i32) {
        let y = self.floor + 2;
        self.shadow(x, 20);
        self.rect(x + 1, y - 9, 18, 9, 0x6a72a0);
        self.rect(x + 1, y - 9, 18, 1, 0x9aa4d0);
        self.rect(x + 3, y - 6, 14, 1, DARK_STEEL);
        self.rect(x, y - 19, 20, 10, 0xe0e4ee);
        self.rect(x, y - 19, 20, 1, 0xffffff);
        self.rect(x + 18, y - 18, 2, 9, 0xa8b0c8);
        self.rect(x + 2, y - 17, 7, 3, 0x24406a);
        let ready = (self.tick >> 2) % 2 == 1;
        let lamp = if ready { 0x5fe08a } else { 0xffb040 };
        self.set(x + 11, y - 16, glow(lamp));
        self.rect(x + 2, y - 12, 14, 1, INK);
        let sheet = (self.tick >> 1) % 16;
        self.rect(x + 4, y - 12, 10, sheet.min(5), 0xffffff);
        if sheet > 3 {
            self.rect(x + 5, y - 10, 6, 1, 0x9aa0c0);
        }
        self.rect(x + 3, y - 23, 12, 4, 0xc0c8d8);
        self.rect(x + 4, y - 24, 10, 2, 0xffffff);
    }

    pub(super) fn sofa(&mut self, x: i32, width: i32, color: Rgb) {
        let y = self.floor + 3;
        let seats = (width as f32 / 18.0).round() as i32;
        self.shadow(x, width);
        self.rect(x + 2, y - 20, width - 4, 12, color);
        self.rect(x + 2, y - 20, width - 4, 1, lit(color, 0.35));
        for seam in 1..seats {
            self.rect(x + seam * width / seats, y - 19, 1, 10, shaded(color, 0.25));
        }
        self.rect(x + 2, y - 10, width - 4, 6, mix(color, 0xffffff, 0.1));
        self.rect(x + 2, y - 10, width - 4, 1, lit(color, 0.4));
        self.rect(x + 2, y - 4, width - 4, 3, shaded(color, 0.3));
        self.rect(x, y - 14, 5, 12, color);
        self.rect(x, y - 14, 5, 1, lit(color, 0.4));
        self.rect(x + width - 5, y - 14, 5, 12, shaded(color, 0.12));
        self.rect(x + width - 5, y - 14, 5, 1, lit(color, 0.3));
        self.rect(x + 2, y - 1, 3, 2, INK);
        self.rect(x + width - 5, y - 1, 3, 2, INK);
    }

    pub(super) fn beanbag(&mut self, x: i32, color: Rgb) {
        let y = self.floor + 3;
        self.disc(x + 11, y - 5, 13, 5, color);
        self.disc(x + 6, y - 10, 8, 6, color);
        self.disc(x + 4, y - 13, 4, 2, lit(color, 0.35));
        self.disc(x + 15, y - 2, 9, 2, shaded(color, 0.25));
        self.line((x + 4, y - 7), (x + 12, y - 3), shaded(color, 0.3), 1);
    }

    /// A rack of servers with busy lights.
    pub(super) fn rack(&mut self, x: i32, width: i32, height: i32) {
        const LAMPS: [Rgb; 6] = [0x5fe08a, 0x5fe08a, 0xffd27a, 0x2a3258, 0x5fd8ff, 0x2a3258];
        let floor = self.floor;
        let y = floor + 2 - height;
        self.shadow(x, width);
        self.boxed(x, y, width, height, 0x20243e);
        for unit in (y + 2..floor - 2).step_by(4) {
            self.rect(x + 2, unit, width - 4, 3, 0x343c64);
            self.rect(x + 2, unit, width - 4, 1, 0x5a648c);
            for lamp in 0..(width - 8) / 2 {
                let pace = if (lamp + unit) % 3 == 0 { 3 } else { 1 };
                let state = noise(x * 7 + unit * 3 + lamp + (self.tick >> 2) * pace) % 6;
                self.set(x + 3 + lamp * 2, unit + 1, glow(LAMPS[state as usize]));
            }
            self.rect(x + width - 5, unit + 1, 2, 1, glow(0x5fd8ff));
        }
        let power = self.power(0.42, 0.3);
        let middle = (x + width / 2, floor - height / 2);
        self.light(Light::round(middle, (26, 24), [0.3, 0.75, 1.0], power));
    }
}
