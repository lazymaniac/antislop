//! Everything of the building that is not a room: the sky behind it, its
//! roof, walls and slabs, the lift and the street.

use super::art::{Art, Paint, dither, glow, mix, noise};
use super::building::Building;
use super::cast::ENGINEERS;
use super::people::{Person, Pose, cat};
use super::pixmap::Rgb;
use super::rooms::CONFETTI;

/// The evening from its top down to the horizon.
const SKY: [Rgb; 7] = [
    0x090c22, 0x0e1232, 0x171740, 0x231d4a, 0x33254f, 0x482f4e, 0x5e3f4c,
];
const SHELL: Rgb = 0x1c2138;
const EDGE: Rgb = 0x4a5478;
const EDGE_LIGHT: Rgb = 0x6a7498;
/// Pixels of a cell row.
const ROW: i32 = 4;

/// The construction site: where everything stands, in pixels.
pub(super) struct Site<'a> {
    building: &'a Building,
    /// The size of the whole graph.
    width: i32,
    height: i32,
    /// The first pixels of the first room and after the last one.
    left: i32,
    right: i32,
    top: i32,
    street: i32,
    tick: i32,
    pub(super) seed: i32,
    /// Finished tasks and all of them, for the airship.
    pub(super) score: (usize, usize),
    /// The plan is done, and everybody celebrates.
    pub(super) party: bool,
}

impl<'a> Site<'a> {
    pub(super) fn new(building: &'a Building, (width, height): (i32, i32), tick: i32) -> Self {
        let left = i32::from(building.x) * 2;
        Self {
            building,
            width: width * 2,
            height: height * ROW,
            left,
            right: left + i32::from(building.width()) * 2,
            top: i32::from(building.roof) * ROW,
            street: i32::from(building.street) * ROW,
            tick,
            seed: 0,
            score: (0, 0),
            party: false,
        }
    }

    pub(super) fn paint(&self, art: &mut Art) {
        self.sky(art);
        self.skyline(art);
        if self.party {
            self.fireworks(art);
        }
        self.roof(art);
        self.shell(art);
        for gap in 1..self.building.slots {
            let x = i32::from(self.building.column(gap)) * 2 - 20;
            self.lift(art, x, i32::from(gap));
        }
        self.street(art);
    }

    /// The same small number for the same thing in this session.
    fn chance(&self, thing: i32) -> i32 {
        noise(self.seed ^ thing.wrapping_mul(7919))
    }

    fn sky(&self, art: &mut Art) {
        let (first, last) = art.rows();
        let (from, to) = art.columns();
        for y in first..last {
            let depth = (y as f32 / self.height as f32).clamp(0.0, 0.999) * 6.0;
            let shade = depth as usize;
            for x in from..to {
                let next = depth.fract() > dither(x, y) * 0.3 + 0.35;
                art.set(x, y, SKY[(shade + usize::from(next)).min(6)]);
            }
        }
        self.stars(art);
        self.clouds(art);
    }

    /// At most one star in each square of the sky.
    fn stars(&self, art: &mut Art) {
        const SQUARE: i32 = 18;
        let ((from, to), (first, last)) = (art.columns(), art.rows());
        for row in first / SQUARE..=last / SQUARE {
            for column in from / SQUARE..=to / SQUARE {
                let chance = self.chance(row * 1009 + column);
                let twinkles = (chance + (self.tick >> 3)) % 17 == 0;
                if chance % 3 == 0 && !twinkles {
                    let x = column * SQUARE + chance / 3 % SQUARE;
                    let y = row * SQUARE + chance / 61 % SQUARE;
                    art.set(
                        x,
                        y,
                        [0x3c4470, 0x59628e, 0x8d96bc][(chance / 7 % 3) as usize],
                    );
                }
            }
        }
    }

    fn clouds(&self, art: &mut Art) {
        const BAND: i32 = 34;
        let (first, last) = art.rows();
        let way = self.width + 80;
        for band in (first / BAND).max(0)..=last / BAND {
            let chance = self.chance(band + 500);
            let drift = self.tick * (1 + band % 3) / 9;
            let x = (chance % way + drift) % way - 60;
            let y = band * BAND + chance / 11 % 20;
            let width = 18 + band % 4 * 7;
            let sky = SKY[(y * 6 / self.height.max(1)).clamp(0, 6) as usize];
            let color = mix(sky, 0xc8b0e0, 0.12);
            art.rect(x, y, width, 2, color);
            art.rect(x + 4, y - 2, width - 10, 2, color);
            art.rect(x + 3, y + 2, width - 8, 1, mix(color, SKY[0], 0.3));
        }
    }

    /// The town far behind the lowest floors.
    fn skyline(&self, art: &mut Art) {
        let ground = self.street.min(self.height);
        if art.rows().1 <= ground - 170 {
            return;
        }
        let mut x = 0;
        let mut house = 0;
        while x < art.columns().1 {
            let width = 7 + self.chance(house) % 8;
            let height = 70 + self.chance(house + 9000) % 90;
            if x + width > art.columns().0 {
                let top = ground - height;
                art.rect(x, top, width, height, 0x1e1a38);
                art.rect(x, top, 1, height, 0x2b2446);
                for y in (top + 3..ground - 4).step_by(4) {
                    for column in (1..width - 1).step_by(2) {
                        let window = noise(column * y + house);
                        if window % 5 < 2 {
                            let dark = (window + self.tick / 60) % 9 == 0;
                            let color = if dark { 0x3a2c50 } else { 0x86624e };
                            art.set(x + column, y, color);
                        }
                    }
                }
            }
            x += width;
            house += 1;
        }
    }

    fn shell(&self, art: &mut Art) {
        let (left, right) = (self.left - 3, self.right + 3);
        let height = self.street - self.top;
        art.rect(left, self.top - 2, right - left, height + 2, SHELL);
        art.rect(left - 1, self.top - 4, right - left + 2, 3, 0x5a6488);
        art.rect(left - 1, self.top - 4, right - left + 2, 1, 0x8a94b8);
        let mut above = None;
        for floor in &self.building.floors {
            let (y, height) = (i32::from(floor.y) * ROW, i32::from(floor.height) * ROW);
            if let Some(slab) = above {
                self.slab(art, slab, y - slab);
            }
            above = Some(y + height);
        }
        if let Some(slab) = above.filter(|slab| *slab < self.street) {
            self.slab(art, slab, self.street - slab);
        }
        for x in [left, right - 2] {
            art.rect(x, self.top, 2, height, EDGE);
            art.rect(x, self.top, 1, height, EDGE_LIGHT);
        }
    }

    /// What is between a ceiling and the floor above it.
    fn slab(&self, art: &mut Art, y: i32, height: i32) {
        let (first, last) = art.rows();
        if y + height < first || y > last {
            return;
        }
        let (left, width) = (self.left - 1, self.right - self.left + 2);
        art.rect(left, y, width, height, 0x252b47);
        art.rect(left, y, width, 1, 0x12162a);
        art.rect(left, y + height - 1, width, 1, 0x3c4568);
        for x in (left + 5..left + width - 28).step_by(26) {
            art.rect(x, y + 1, 1, height - 2, SHELL);
            if height < 8 {
                continue;
            }
            match noise(x * 3 + y) % 5 {
                // A ventilation grille.
                0 => {
                    art.rect(x + 6, y + height - 4, 12, 2, 0x343c60);
                    for slit in 0..5 {
                        art.rect(x + 7 + slit * 2, y + height - 4, 1, 2, SHELL);
                    }
                }
                // An emergency light.
                1 => {
                    art.rect(x + 3, y + height - 3, 3, 1, EDGE);
                    art.set(x + 4, y + height - 2, 0xffb060);
                }
                // A duct.
                2 => {
                    art.rect(x + 3, y + 3, 20, 3, 0x2f3658);
                    art.rect(x + 3, y + 3, 20, 1, 0x3f486e);
                    for joint in (0..20).step_by(5) {
                        art.rect(x + 3 + joint, y + 3, 1, 3, 0x232843);
                    }
                }
                // Cables.
                3 => {
                    for (row, color) in (0..).zip([0x4a3a50, 0x2f4a58, 0x4a4838]) {
                        art.rect(x, y + 3 + row * 2, 26, 1, color);
                    }
                }
                _ => {}
            }
        }
    }

    fn lift(&self, art: &mut Art, x: i32, number: i32) {
        const WIDTH: i32 = 20;
        let (top, height) = (self.top, self.street - self.top);
        art.rect(x, top, WIDTH, height, 0x10142a);
        for y in (top..self.street).step_by(6) {
            art.rect(x + 1, y, 1, 3, 0x2c3560);
            art.rect(x + WIDTH - 2, y, 1, 3, 0x2c3560);
        }
        for side in [x, x + WIDTH - 1] {
            art.rect(side, top, 1, height, 0x3c4568);
        }
        let stops: Vec<i32> = self
            .building
            .floors
            .iter()
            // Nobody gets out where the lights are off.
            .filter(|floor| !floor.is_closed())
            .map(|floor| i32::from(floor.y + floor.height - floor.strip()) * ROW)
            .collect();
        for stop in &stops {
            art.rect(x + 2, *stop, WIDTH - 4, 1, EDGE);
            art.set(x + WIDTH - 3, stop - 20, 0xffb060);
        }
        self.cabin(art, x, number, &stops);
    }

    /// The cabin waits, closes, travels and opens again.
    fn cabin(&self, art: &mut Art, x: i32, number: i32, stops: &[i32]) {
        const TRIP: i32 = 110;
        const ORDER: [usize; 9] = [4, 6, 3, 7, 2, 5, 6, 1, 4];
        const RIDERS: [usize; 5] = [1, 8, 4, 6, 7];
        if stops.is_empty() {
            return;
        }
        let tick = self.tick + number * 57;
        let trip = (tick / TRIP + number) as usize;
        let part = (tick % TRIP) as f32 / TRIP as f32;
        let stop = |trip: usize| stops[ORDER[trip % ORDER.len()] % stops.len()] as f32;
        let (from, to) = (stop(trip), stop(trip + 1));
        let way = match part {
            ..0.3 => 0.0,
            0.8.. => 1.0,
            _ => (1.0 - ((part - 0.3) / 0.5 * std::f32::consts::PI).cos()) / 2.0,
        };
        let stands = from == to || !(0.3..0.8).contains(&part);
        let y = (from + (to - from) * way).round() as i32 - 35;
        art.rect(x + 9, self.top, 1, y - self.top, EDGE_LIGHT);
        art.rect(x + 11, self.top, 1, y - self.top, EDGE);
        art.rect(x + 2, y - 2, 16, 2, 0x8a94b8);
        art.rect(x + 2, y, 16, 35, 0xe8c890);
        art.rect(x + 3, y + 1, 14, 33, 0xb88a5c);
        art.rect(x + 3, y + 1, 14, 2, 0xfff4d0);
        art.rect(x + 3, y + 20, 14, 1, 0x8a5a3c);
        // Whoever rides is seen through the doors only.
        let mut inside = Art::window((3, 1), (14, 33));
        let pose = if trip.is_multiple_of(2) {
            Pose::Sip
        } else {
            Pose::Phone
        };
        let rider = Person {
            seed: trip as i32 % 50,
            ..Person::new(&ENGINEERS[RIDERS[trip % RIDERS.len()]], pose, self.tick)
        };
        rider.stand(&mut inside, 3, 34);
        for row in 1..34 {
            for column in 3..17 {
                if let Some(color) = inside.get(column, row) {
                    art.set(x + column, y + row, mix(color, 0x6a3a2a, 0.12));
                }
            }
        }
        let open = if stands {
            let near = if part < 0.3 {
                part.min(0.3 - part)
            } else {
                (1.0 - part).min(part - 0.8)
            };
            (near.max(0.0) / 0.06).min(1.0)
        } else {
            0.0
        };
        self.doors(art, (x, y), (7.0 * (1.0 - open)).round() as i32);
        // Whoever only passes by does not outshine who works.
        for row in 0..35 {
            for column in 2..18 {
                if let Some(color) = art.get(x + column, y + row) {
                    art.set(x + column, y + row, mix(color, super::colors::NIGHT, 0.42));
                }
            }
        }
    }

    fn doors(&self, art: &mut Art, (x, y): (i32, i32), closed: i32) {
        for row in 1..34 {
            for column in 0..closed {
                for glass in [x + 3 + column, x + 16 - column] {
                    let color = if column == closed - 1 {
                        0xb8c8e0
                    } else {
                        let behind = art.get(glass, y + row).unwrap_or(0x9ab0d0);
                        let shine = (glass * 2 + row) % 17 < 2;
                        mix(behind, 0x8ab0d8, if shine { 0.4 } else { 0.12 })
                    };
                    art.set(glass, y + row, color);
                }
            }
        }
        art.rect(x + 2, y + 34, 16, 1, EDGE);
    }

    fn street(&self, art: &mut Art) {
        let (y, width) = (self.street, self.width);
        if art.rows().1 <= y || self.height - y < 12 {
            return;
        }
        art.rect(0, y, width, self.height - y, 0x3a3450);
        art.rect(0, y, width, 2, 0xa8a0b8);
        art.rect(0, y + 2, width, 5, 0x7a7494);
        for x in (0..width).step_by(12) {
            art.rect(x, y + 2, 1, 5, 0x5f5a7a);
        }
        art.rect(0, y + 7, width, 1, 0x2a2440);
        for x in (6..width).step_by(26) {
            art.rect(x, y + 17, 12, 1, 0xe8d8a0);
        }
        let way = width + 200;
        car(art, self.tick * 11 / 5 % way - 60, y, 0xe0a03c, false);
        car(art, width + 60 - self.tick * 8 / 5 % way, y, 0x4c8ad0, true);
    }

    fn roof(&self, art: &mut Art) {
        let ground = self.top - 4;
        if ground < 20 || art.rows().0 > ground {
            return;
        }
        let width = self.right - self.left;
        let sign = SIGN_WIDTH + 4;
        // The sign stands in the middle; with little room it has the roof to
        // itself.
        let middle = self.left + (width - sign) / 2 - if width > 250 { 16 } else { 8 };
        let tall = ground >= 48;
        if tall {
            let moon = (self.right - 10).min(self.width - 12);
            art.disc(moon, ground - 45, 8, 8, 0xfff0c8);
            art.disc(moon - 3, ground - 47, 2, 2, 0xe8d4a8);
            art.disc(moon + 3, ground - 42, 1, 1, 0xe8d4a8);
            self.airship(art, ground - 42);
        }
        self.sign(art, middle.max(self.left), ground);
        if width < 200 {
            return;
        }
        water_tank(art, self.left + 8, ground);
        self.dish(art, self.left + 40, ground);
        let garden = middle + sign + 8;
        self.lights(art, garden, self.right - 4, ground);
        planter(art, garden + 4, ground);
        // Asleep between the legs of the sign, clear of what people say below.
        cat(art, (middle + 69, ground), 0xe0944a, true, self.tick);
        if self.party {
            self.celebrate(art, ground);
        } else {
            self.break_time(art, ground);
        }
    }

    /// Rockets above the town: one after another, each in a color and at a
    /// place of its own.
    fn fireworks(&self, art: &mut Art) {
        const LASTS: i32 = 48;
        const RISES: i32 = 14;
        let sky = self.top - 6;
        if sky < 40 {
            return;
        }
        for rocket in 0..3 {
            let tick = self.tick + rocket * LASTS / 3;
            let chance = self.chance(tick / LASTS * 3 + rocket);
            // Not behind the guests on the roof.
            let wide = (self.right - 110 - self.left).max(1);
            let (x, y) = (self.left + chance % wide, 10 + chance / 13 % (sky / 2));
            let color = CONFETTI[chance as usize % CONFETTI.len()];
            let time = tick % LASTS;
            if time < RISES {
                let at = sky - (sky - y) * time / RISES;
                art.rect(x, at, 1, 5, glow(mix(0xffe8b0, SKY[2], 0.3)));
                continue;
            }
            let age = (time - RISES) as f32 / (LASTS - RISES) as f32;
            if age < 0.12 {
                art.disc(x, y, 4, 4, glow(0xfff4d8));
            }
            burst(art, (x, y), age, color);
        }
    }

    /// The whole team is on the roof, with balloons.
    fn celebrate(&self, art: &mut Art, ground: i32) {
        const GUESTS: [(usize, i32, Pose); 4] = [
            (6, 78, Pose::Cheer),
            (4, 58, Pose::Laugh),
            (2, 38, Pose::Cheer),
            (8, 18, Pose::Sip),
        ];
        for (balloon, x) in (0..).zip([92, 86, 8, 2]) {
            let sway = ((self.tick + balloon * 11) as f32 / 9.0).sin() * 1.6;
            let x = self.right - x;
            let (top, y) = (x + sway.round() as i32, ground - 30 - balloon % 2 * 5);
            let color = CONFETTI[balloon as usize % CONFETTI.len()];
            art.line((x, ground - 1), (top, y + 5), 0x8a94b8, 1);
            art.disc(top, y, 4, 5, color);
            art.rect(top - 2, y - 3, 1, 2, mix(color, 0xffffff, 0.6));
        }
        for (seed, (guest, x, pose)) in (0..).zip(GUESTS) {
            let hop = match pose {
                Pose::Cheer => [0, 1, 3, 1][((self.tick / 2 + seed) % 4) as usize],
                _ => 0,
            };
            let person = Person {
                seed: seed * 7 + 2,
                flip: seed >= 2,
                mug: Some(CONFETTI[seed as usize]),
                ..Person::new(&ENGINEERS[guest], pose, self.tick)
            };
            person.stand(art, self.right - x, ground + 1 - hop);
        }
    }

    /// Two people who are not at their desks.
    fn break_time(&self, art: &mut Art, ground: i32) {
        let person = |look, pose, seed, mug, flip| Person {
            seed,
            flip,
            mug: Some(mug),
            ..Person::new(look, pose, self.tick)
        };
        person(&ENGINEERS[6], Pose::Talk, 3, 0xffd87a, false).stand(
            art,
            self.right - 48,
            ground + 1,
        );
        person(&ENGINEERS[2], Pose::Laugh, 8, 0x7fe0ff, true).stand(
            art,
            self.right - 24,
            ground + 1,
        );
    }

    /// The airship carries the score of the plan.
    fn airship(&self, art: &mut Art, y: i32) {
        const INK: Rgb = 0x7ff0c8;
        let score = match self.score {
            (_, 0) => "0/0".to_owned(),
            (done, total) => format!("{done}/{total}"),
        };
        let text = score.len() as i32 * 4 + 1;
        let half = (text / 2 + 10).max(20);
        let way = self.width + 4 * half;
        let x = (self.tick / 4 + 120) % way - 2 * half;
        let y = y + ((self.tick as f32 / 20.0).sin() * 1.0).round() as i32;
        let middle = x + half;
        art.disc(middle, y, half, 7, 0x8a7ac8);
        art.disc(middle - 1, y - 2, half - 4, 4, 0xb8a8f0);
        art.rect(x - 3, y - 6, 6, 3, 0x5a4a98);
        art.rect(x - 3, y + 4, 6, 3, 0x5a4a98);
        art.rect(middle - 6, y + 7, 12, 3, 0x4a3a78);
        art.rect(middle - 4, y + 8, 2, 1, 0xffe08a);
        art.rect(middle + 1, y + 8, 2, 1, 0xffe08a);
        art.rect(middle - text / 2 - 1, y - 3, text + 2, 7, 0x1a1638);
        for (column, letter) in (0..).zip(score.bytes()) {
            art.stamp(
                middle - text / 2 + column * 4 + 1,
                y - 2,
                digit(letter),
                |ink| (ink == b'1').then_some(INK),
            );
        }
    }

    fn sign(&self, art: &mut Art, x: i32, ground: i32) {
        let flickers = self.tick % 130 < 3;
        for (row, line) in (0..).zip(SIGN) {
            for (column, letter) in (0..).zip(line.bytes()) {
                if letter == b'1' {
                    let off = flickers && (25..34).contains(&column);
                    let color = if off { 0x2f5a58 } else { 0x9ff4d8 };
                    art.rect(x + 4 + column * 2, ground - 23 + row * 2, 2, 2, color);
                }
            }
        }
        for leg in [8, 36, 68, 86] {
            art.rect(x + leg, ground - 13, 1, 13, EDGE);
        }
        art.rect(x, ground - 12, SIGN_WIDTH + 4, 1, EDGE);
    }

    fn dish(&self, art: &mut Art, x: i32, ground: i32) {
        art.rect(x, ground - 9, 2, 9, 0x8a94b8);
        art.disc(x, ground - 14, 6, 5, 0xc8d0e8);
        art.disc(x + 2, ground - 15, 5, 4, 0x8a94b8);
        art.line((x + 2, ground - 15), (x + 8, ground - 20), 0xe0e4f0, 1);
        let on = (self.tick >> 3) % 2 == 1;
        art.set(x + 9, ground - 21, if on { 0xff5f5f } else { 0x6a2030 });
    }

    /// A string of lights between two poles.
    fn lights(&self, art: &mut Art, from: i32, to: i32, ground: i32) {
        const BULBS: [Rgb; 3] = [0xffd87a, 0xff9a6a, 0x9af0c8];
        for x in from..to {
            let sag = ((x - from) as f32 / 43.0 * std::f32::consts::PI)
                .sin()
                .powi(2)
                * 4.0;
            let y = ground - 28 + sag.round() as i32;
            art.set(x, y, 0x3c4568);
            if x % 7 == 0 {
                art.rect(x, y + 1, 2, 2, BULBS[((x + (self.tick >> 4)) % 3) as usize]);
            }
        }
        for pole in [from - 1, to] {
            art.rect(pole, ground - 29, 2, 29, 0x5a6488);
        }
    }
}

const SIGN_WIDTH: i32 = 88;
/// ANTISLOP, two pixels to a letter's dot.
const SIGN: [&str; 5] = [
    "01110.10001.11111.1.01111.1....01110.11110",
    "11011.11001.00100.1.11000.1....11011.11011",
    "11011.11101.00100.1.01110.1....11011.11110",
    "11111.10111.00100.1.00011.1....11011.11000",
    "11011.10011.00100.1.11110.11111.01110.11000",
];

fn digit(letter: u8) -> &'static [&'static str] {
    match letter {
        b'0' => &["111", "101", "101", "101", "111"],
        b'1' => &["010", "110", "010", "010", "111"],
        b'2' => &["111", "001", "111", "100", "111"],
        b'3' => &["111", "001", "111", "001", "111"],
        b'4' => &["101", "101", "111", "001", "001"],
        b'5' => &["111", "100", "111", "001", "111"],
        b'6' => &["111", "100", "111", "101", "111"],
        b'7' => &["111", "001", "010", "010", "010"],
        b'8' => &["111", "101", "111", "101", "111"],
        b'9' => &["111", "101", "111", "001", "111"],
        _ => &["001", "001", "010", "100", "100"],
    }
}

fn car(art: &mut Art, x: i32, street: i32, color: Rgb, left: bool) {
    let y = street + 11;
    art.rect(x, y, 34, 8, color);
    art.rect(x + 7, y - 6, 19, 7, mix(color, 0xffffff, 0.2));
    art.rect(x + 9, y - 5, 7, 5, 0x9ad0f0);
    art.rect(x + 18, y - 5, 7, 5, 0x9ad0f0);
    art.rect(x, y, 34, 1, mix(color, 0xffffff, 0.4));
    for wheel in [6, 24] {
        art.rect(x + wheel, y + 5, 6, 6, 0x181428);
        art.rect(x + wheel + 2, y + 7, 2, 2, 0xb0b8d0);
    }
    art.rect(if left { x } else { x + 32 }, y + 2, 2, 2, 0xfff4c0);
}

fn water_tank(art: &mut Art, x: i32, ground: i32) {
    art.rect(x, ground - 24, 18, 15, 0x9a5f3c);
    for board in (2..18).step_by(4) {
        art.rect(x + board, ground - 24, 1, 15, 0x6e4230);
    }
    art.rect(x, ground - 24, 18, 1, 0xd89a68);
    for step in 0..5 {
        art.rect(x + step * 2, ground - 25 - step, 18 - step * 4, 1, 0x5a6488);
    }
    for leg in [2, 14] {
        art.rect(x + leg, ground - 9, 2, 9, 0x5a6488);
    }
}

fn planter(art: &mut Art, x: i32, ground: i32) {
    const LEAVES: [Rgb; 3] = [0x4fa060, 0x6cb868, 0x3f8a5a];
    art.rect(x, ground - 6, 26, 6, 0x8a5a40);
    art.rect(x, ground - 6, 26, 1, 0xc88a5c);
    for plant in 0..8 {
        let up = plant % 3;
        art.disc(
            x + 3 + plant * 3,
            ground - 9 - up,
            2,
            3,
            LEAVES[up as usize],
        );
        if plant % 2 == 1 {
            art.set(x + 3 + plant * 3, ground - 11 - up, 0xff9ab8);
        }
    }
}

/// What is left of a rocket at `age`, from 0 to 1: sparks that slow down, sink
/// and burn out, each with a tail.
fn burst(art: &mut Art, (x, y): (i32, i32), age: f32, color: Rgb) {
    const RAYS: i32 = 14;
    const TAIL: i32 = 5;
    for ray in 0..RAYS {
        let turn = ray as f32 / RAYS as f32 * std::f32::consts::TAU;
        let long = if ray % 2 == 0 { 19.0 } else { 12.0 };
        for behind in (0..TAIL).rev() {
            let age_then = (age - behind as f32 * 0.05).max(0.0);
            let reach = long * (1.0 - (1.0 - age_then).powi(3));
            let dx = turn.cos() * reach;
            let dy = turn.sin() * reach + age_then * age_then * 7.0;
            let gone = (age * 1.2 - 0.35).max(0.0) + behind as f32 * 0.17;
            if gone < 0.95 {
                let head = if behind == 0 && age < 0.7 { 2 } else { 1 };
                let spark = glow(mix(color, SKY[1], gone));
                art.rect(x + dx as i32, y + dy as i32, head, head, spark);
            }
        }
    }
}
