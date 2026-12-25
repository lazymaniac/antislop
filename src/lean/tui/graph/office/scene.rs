//! Life behind the desks. There are few scenes, all of them dim and silent;
//! what they lack in color they make up for in movement. Everything follows
//! from the clock and the session's seed, so only what is on screen is drawn.

use super::colors::*;
use super::figures::{Act, cat, dog, person, sitting_cat, vacuum};
use super::stage::Stage;

/// Rows of the back wall for a viewport of `height` rows; without a viewport
/// or on a small one the room starts at the floor.
pub(in crate::lean::tui::graph) fn wall_rows(height: Option<u16>) -> u16 {
    match height {
        Some(height) if height >= 34 => 7,
        Some(height) if height >= 24 => 4,
        _ => 0,
    }
}

/// Repeatable chance: the room must look the same in every frame.
pub(super) struct Dice(u64);

impl Dice {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// Below `sides`, by SplitMix64.
    pub(super) fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((value ^ (value >> 31)) % sides.max(1) as u64) as usize
    }
}

/// What people do when they should be at their desks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Scene {
    TellingOff,
    Couch,
    PingPong,
    Printer,
    WaterCooler,
    Fetch,
    MugAndCat,
    Forecast,
    Party,
    Cleaning,
}

impl Scene {
    pub(super) const ALL: [Self; 10] = [
        Self::TellingOff,
        Self::Couch,
        Self::PingPong,
        Self::Printer,
        Self::WaterCooler,
        Self::Fetch,
        Self::MugAndCat,
        Self::Forecast,
        Self::Party,
        Self::Cleaning,
    ];
    /// Columns and rows of terminal cells.
    pub(super) const SIZE: (i32, i32) = (44, 11);

    /// Draws the scene with its top-left corner at pixel `(x, y)`.
    pub(super) fn draw(self, stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
        let floor = (x, y + 38);
        stage.behind(floor, &[(6, 0, 76, 1, MID)]);
        match self {
            Self::TellingOff => telling_off(stage, floor, tick),
            Self::Couch => couch(stage, floor, tick),
            Self::PingPong => ping_pong(stage, floor, tick),
            Self::Printer => printer(stage, floor, tick),
            Self::WaterCooler => water_cooler(stage, floor, tick),
            Self::Fetch => fetch(stage, floor, tick),
            Self::MugAndCat => mug_and_cat(stage, floor, tick),
            Self::Forecast => forecast(stage, floor, tick),
            Self::Party => party(stage, floor, tick),
            Self::Cleaning => cleaning(stage, floor, tick),
        }
    }
}

/// Somebody gets yelled at, stops the yelling for a breath, and goes on.
fn telling_off(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let yelling = tick % 70 < 50;
    let step = tick / 3;
    let act = if yelling { Act::Yell } else { Act::Stand };
    person(stage, (x + 20, y), false, act, step);
    let act = if yelling { Act::Cower } else { Act::Stand };
    person(stage, (x + 60, y), true, act, step);
    if yelling {
        for wave in 0..3 {
            let at = 36 + ((step as i32 + wave * 3) % 9) * 2;
            let spread = (at - 36) / 4;
            stage.behind(
                (x + at, y - 13),
                &[(0, -spread, 2, 1, EDGE), (0, 3 + spread, 2, 1, EDGE)],
            );
        }
        // The report in question.
        let fall = (tick % 25) as i32;
        let sheet = (34 + fall, -22 + fall * fall / 30, 4, 3, HIGH);
        stage.behind((x, y), &[sheet]);
    }
}

/// Research: ten hours of it, with a cat in the leading role.
fn couch(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let step = tick / 3;
    let flicker = if (tick / 5).is_multiple_of(3) {
        LOW
    } else {
        GLOW
    };
    let jump = [0, 2, 3, 2][(step % 4) as usize];
    let across = (step % 11) as i32;
    stage.behind(
        (x, y),
        &[
            (58, -18, 20, 12, EDGE),
            (59, -17, 18, 10, flicker),
            (60 + across, -11 - jump, 5, 3, SPARK),
            (64 + across, -13 - jump, 2, 2, SPARK),
            (67, -6, 2, 6, MID),
        ],
    );
    let funny = tick % 60 >= 25;
    for (at, delay) in [(17, 0), (28, 1)] {
        let act = if funny { Act::Giggle } else { Act::Sit };
        person(stage, (x + at, y - 2), false, act, step + delay);
    }
    stage.behind(
        (x, y),
        &[
            (11, -13, 4, 11, WOOD),
            (11, -7, 24, 5, WOOD),
            (13, -2, 2, 2, MID),
            (32, -2, 2, 2, MID),
        ],
    );
}

/// The league: a rally over the net, back and forth.
fn ping_pong(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    const HEIGHT: [i32; 12] = [2, 5, 7, 8, 8, 6, 3, 0, 3, 4, 4, 2];
    let turn = tick % 24;
    let along = (turn % 12) as i32;
    let from_left = turn < 12;
    // Whoever just hit the ball still has the bat up.
    person(
        stage,
        (x + 15, y),
        false,
        Act::Paddle,
        u64::from(from_left && along < 4),
    );
    person(
        stage,
        (x + 66, y),
        true,
        Act::Paddle,
        u64::from(!from_left && along < 4),
    );
    let ball = if from_left {
        28 + along * 3
    } else {
        60 - along * 3
    };
    stage.behind(
        (x, y),
        &[
            (29, -9, 30, 2, HIGH),
            (32, -7, 1, 7, MID),
            (55, -7, 1, 7, MID),
            (43, -12, 1, 3, EDGE),
            (ball, -11 - HEIGHT[along as usize], 2, 2, SPARK),
        ],
    );
}

/// The printer had it coming.
fn printer(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let step = tick / 4;
    person(stage, (x + 24, y), false, Act::Kick, step);
    let shake = (step % 2) as i32 * 2;
    for sheet in 0..4 {
        let age = ((tick + sheet * 8) % 32) as i32;
        let rise = age - age * age / 24;
        let at = (46 + sheet as i32 * 4 + age / 2, -16 - rise, 4, 2, HIGH);
        stage.behind((x, y), &[at]);
    }
    for puff in 0..3 {
        let age = ((tick / 2 + puff * 6) % 18) as i32;
        stage.behind(
            (x, y),
            &[(54 + age % 3 - puff as i32, -18 - age, 3, 2, LOW)],
        );
    }
    stage.behind(
        (x + shake, y),
        &[
            (40, -12, 20, 12, MID),
            (43, -16, 14, 4, HIGH),
            (40, -12, 20, 1, HIGH),
            (43, -5, 14, 1, LOW),
            (56, -10, 2, 1, SPARK),
        ],
    );
}

/// Where decisions are made. First the story, then everybody laughs.
fn water_cooler(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let step = tick / 3;
    let bubble = (tick / 2 % 6) as i32;
    stage.behind(
        (x, y),
        &[
            (38, -22, 8, 8, GLOW),
            (41, -15 - bubble, 1, 1, SPARK),
            (38, -14, 8, 14, MID),
            (40, -10, 4, 4, LOW),
        ],
    );
    let told = tick % 80 >= 45;
    let (teller, listener) = if told {
        (Act::Laugh, Act::Laugh)
    } else {
        (Act::Talk, Act::Stand)
    };
    person(stage, (x + 20, y), false, teller, step);
    person(stage, (x + 58, y), true, listener, step + 1);
}

/// A ball, a dog, and nobody at work.
fn fetch(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let time = (tick % 90) as i32;
    let thrown = u64::from(!(6..80).contains(&time));
    person(stage, (x + 10, y), false, Act::Throw, thrown);
    let ball = match time {
        0..6 => (17, -21),
        6..24 => {
            let age = time - 6;
            (17 + age * 3, -21 - age * 2 + age * age / 5)
        }
        24..34 => (71, -2),
        _ => ((71 - (time - 34) * 5 / 4).max(23), -6),
    };
    let (at, back) = match time {
        0..10 => (24, false),
        10..34 => (24 + (time - 10) * 2, false),
        _ => ((68 - (time - 34) * 5 / 4).max(24), true),
    };
    let running = (10..34).contains(&time) || (at > 24 && back);
    let step = if running { tick / 2 } else { tick / 6 };
    dog(stage, (x + at, y), back, step);
    stage.behind((x, y), &[(ball.0, ball.1, 2, 2, SPARK)]);
}

/// The cat has opinions about mugs.
fn mug_and_cat(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let time = (tick % 80) as i32;
    for at in [18, 34, 50] {
        stage.behind(
            (x + at, y),
            &[
                (0, -15, 15, 15, MID),
                (0, -15, 15, 1, HIGH),
                (6, -11, 3, 1, HIGH),
                (6, -5, 3, 1, HIGH),
                (0, -8, 15, 1, LOW),
            ],
        );
    }
    let pushing = (22..34).contains(&time);
    sitting_cat(stage, (x + 27, y - 15), pushing, tick / 6);
    let mug = match time {
        0..26 => (21, -19),
        26..34 => (21 - (time - 26) * 3 / 4, -19),
        34..42 => (14, -19 + (time - 34) * (time - 34) / 3),
        _ => {
            // No regrets.
            let shards = [
                (11, -1, 2, 1, EDGE),
                (15, -2, 2, 2, EDGE),
                (19, -1, 1, 1, EDGE),
            ];
            stage.behind((x, y), &shards);
            return;
        }
    };
    stage.behind(
        (x + mug.0, y + mug.1),
        &[(0, 0, 4, 4, EDGE), (-1, 1, 1, 2, EDGE)],
    );
}

/// The quarterly number, explained to somebody with a phone.
fn forecast(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    const BARS: [i32; 8] = [13, 11, 12, 9, 7, 8, 4, 2];
    let mut board = vec![
        (30, -26, 34, 20, EDGE),
        (31, -25, 32, 18, LOW),
        (35, -6, 1, 6, MID),
        (58, -6, 1, 6, MID),
    ];
    let grown = (tick % 70) as i32;
    for (index, height) in (0..).zip(BARS) {
        let height = height.min(grown - index * 4);
        if height > 0 {
            board.push((
                33 + index * 4 - i32::from(index > 6),
                -8 - height,
                2,
                height,
                HIGH,
            ));
        }
    }
    stage.behind((x, y), &board);
    person(stage, (x + 17, y), false, Act::Point, tick / 8);
    person(stage, (x + 69, y), true, Act::Phone, 0);
}

/// Somebody turned forty builds.
fn party(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let step = tick / 4;
    let flame = (tick / 3 % 2) as i32;
    let mut table = vec![
        (33, -8, 22, 2, HIGH),
        (35, -6, 1, 6, MID),
        (52, -6, 1, 6, MID),
        (38, -13, 12, 5, WOOD),
        (38, -13, 12, 1, EDGE),
    ];
    for candle in [40, 43, 46] {
        table.push((candle, -15, 1, 2, EDGE));
        table.push((candle, -16 - flame, 1, 1, LAMP));
    }
    for piece in 0..7 {
        let fall = ((tick + piece * 9) % 34) as i32;
        let drift = (fall / 5) % 3;
        let color = [HIGH, WOOD, LEAF][(piece % 3) as usize];
        table.push((
            12 + (piece * 23 % 64) as i32 + drift,
            -34 + fall,
            2,
            1,
            color,
        ));
    }
    stage.behind((x, y), &table);
    person(stage, (x + 20, y), false, Act::Cheer, step);
    person(stage, (x + 61, y), true, Act::Cheer, step + 1);
}

/// Cleaning up after all of them, while the vacuum has a passenger.
fn cleaning(stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
    let there_and_back = |span: i32, pace: u64| {
        let at = (tick / pace) as i32 % (span * 2);
        (at.min(span * 2 - at), at >= span)
    };
    let (at, back) = there_and_back(20, 5);
    person(stage, (x + 12 + at, y), back, Act::Mop, tick / 4);
    let (at, _) = there_and_back(18, 3);
    vacuum(stage, (x + 50 + at, y), tick / 6);
}

/// One thing beside a pair of desks, where no scene fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Corner {
    Plant,
    SleepingCat,
    PhoneBreak,
    CatInBox,
    WaitingDog,
}

impl Corner {
    pub(super) const ALL: [Self; 5] = [
        Self::Plant,
        Self::SleepingCat,
        Self::PhoneBreak,
        Self::CatInBox,
        Self::WaitingDog,
    ];
    /// Columns and rows of terminal cells.
    pub(super) const SIZE: (i32, i32) = (12, 10);

    pub(super) fn draw(self, stage: &mut Stage, (x, y): (i32, i32), tick: u64) {
        let (x, y) = (x + 1, y + 34);
        let slow = (tick / 12 % 2) as i32;
        stage.behind((x, y), &[(2, 0, 18, 1, MID)]);
        match self {
            Self::Plant => stage.behind(
                (x, y),
                &[
                    (6, -6, 9, 6, WOOD),
                    (9, -14, 3, 8, LEAF),
                    (5 - slow, -13, 4, 3, LEAF),
                    (12 + slow, -16, 4, 3, LEAF),
                    (7 + slow, -19, 3, 5, LEAF),
                ],
            ),
            Self::SleepingCat => stage.behind(
                (x, y),
                &[
                    (4, -4 - slow, 10, 4 + slow, HIGH),
                    (12, -7, 5, 5, EDGE),
                    (12, -8, 1, 1, EDGE),
                    (16, -8, 1, 1, EDGE),
                    (2, -2 - slow, 2, 1, HIGH),
                ],
            ),
            Self::PhoneBreak => {
                let act = if tick % 70 < 40 {
                    Act::Phone
                } else {
                    Act::Laugh
                };
                person(stage, (x + 7, y), false, act, tick / 3);
            }
            Self::CatInBox => {
                let hidden = [0, 0, 0, 5, 9, 9, 9, 5][(tick / 6 % 8) as usize];
                sitting_cat(stage, (x + 8, y - 5 + hidden), false, tick / 6);
                stage.behind(
                    (x, y),
                    &[
                        (4, -8, 14, 8, WOOD),
                        (3, -9, 4, 1, MID),
                        (15, -9, 4, 1, MID),
                    ],
                );
            }
            Self::WaitingDog => {
                dog(stage, (x + 5, y), true, 0);
                let wag = (tick / 4 % 2) as i32 * 3;
                stage.behind((x, y), &[(18, -11 + wag, 2, 2, HIGH)]);
            }
        }
    }
}

/// Who crosses the room behind a row of desks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Passer {
    Dog,
    Carrier,
    Cat,
    Vacuum,
}

impl Passer {
    pub(super) const ALL: [Self; 4] = [Self::Dog, Self::Carrier, Self::Cat, Self::Vacuum];

    /// `floor` is the bottom of the desks, in pixels, and `width` the room's.
    pub(super) fn draw(self, stage: &mut Stage, floor: i32, width: i32, salt: usize, tick: u64) {
        let pace = if self == Self::Dog { 2 } else { 1 };
        let left = salt % 2 == 1;
        // Now and then nobody passes for a while.
        let way = width + 160;
        let at = ((tick * pace + salt as u64) % way as u64) as i32 - 20;
        let x = if left { width - at } else { at };
        match self {
            Self::Dog => dog(stage, (x, floor + 10), left, tick / 2),
            Self::Carrier => person(stage, (x, floor - 3), left, Act::Carry, tick / 3),
            Self::Cat => cat(stage, (x, floor + 10), left, tick / 3),
            Self::Vacuum => vacuum(stage, (x, floor + 10), tick / 6),
        }
    }
}

/// The far wall: windows, and the few who are still at work out there.
pub(super) fn wall(stage: &mut Stage, width: i32, rows: i32, tick: u64) {
    const EVERY: i32 = 104;
    const TOWERS: [i32; 7] = [6, 10, 4, 8, 11, 5, 7];
    let height = rows * 4;
    if height == 0 {
        return;
    }
    stage.behind(
        (0, 0),
        &[
            (0, 0, width, height, WALL),
            (0, height - 3, width, 2, LOW),
            (0, height - 1, width, 1, NIGHT),
        ],
    );
    if rows < 7 {
        return;
    }
    let margin = (width % EVERY + 40) / 2;
    for window in 0..width / EVERY {
        let x = margin + window * EVERY;
        stage.behind(
            (x, 3),
            &[
                (0, 0, 64, 18, MID),
                (1, 1, 62, 16, LOW),
                (0, 18, 64, 2, HIGH),
            ],
        );
        for (index, tower) in (0..).zip(TOWERS) {
            let left = x + 2 + index * 9;
            stage.behind((left, 20 - tower), &[(0, 0, 7, tower, FLOOR)]);
            if (index as u64 + tick / 150 + window as u64).is_multiple_of(3) {
                stage.behind((left + 2, 22 - tower), &[(0, 0, 2, 2, LAMP)]);
            }
        }
        stage.behind((x, 3), &[(31, 0, 2, 18, MID)]);
    }
}
