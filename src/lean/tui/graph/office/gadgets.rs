//! What piles up on a desk beside the monitor. It belongs to a person, so it
//! keeps its colors; most of it moves while its owner works.

use super::pixmap::{Pixmap, Rgb};

const WOOD: [Rgb; 2] = [0xa87a52, 0x7e5d40];
const STEEL: [Rgb; 2] = [0x788688, 0x4e585b];
const LEAF: [Rgb; 2] = [0x6c8f42, 0x455e2d];
const SKY: [Rgb; 2] = [0x4a8fb8, 0x2c5269];
const BRICK: [Rgb; 2] = [0xad5b50, 0x6e3d36];
const PAPER: Rgb = 0xb0bab8;
const PAPER_SHADE: Rgb = 0x849090;
const PALE: Rgb = 0xd6dedc;
const BALL_WIDTH: i32 = 3;
const BALL_GAP: i32 = 1;
const YELLOW: Rgb = 0xd4b078;
const VIOLET: Rgb = 0xa886cc;
const DARK: Rgb = 0x23282e;
const SCREEN: Rgb = 0x0b1013;
const INK: Rgb = 0x1d1a22;
const COATS: [Rgb; 5] = [0xc68f5d, 0xd4b483, 0xb36a3c, 0x9aa4a8, 0x3c414d];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Gadget {
    Fern,
    Laptop,
    Paperwork,
    Aquarium,
    LavaLamp,
    Duck,
    Pizza,
    Radio,
    Lamp,
    Cans,
    Cat,
    Books,
    Cactus,
    Cradle,
}

impl Gadget {
    pub(super) const ALL: [Self; 14] = [
        Self::Fern,
        Self::Laptop,
        Self::Paperwork,
        Self::Aquarium,
        Self::LavaLamp,
        Self::Duck,
        Self::Pizza,
        Self::Radio,
        Self::Lamp,
        Self::Cans,
        Self::Cat,
        Self::Books,
        Self::Cactus,
        Self::Cradle,
    ];

    /// Pixels it takes on the desk.
    pub(super) fn width(self) -> i32 {
        match self {
            Self::Fern | Self::Aquarium => 17,
            Self::Laptop => 21,
            Self::Paperwork | Self::Duck => 14,
            Self::LavaLamp => 9,
            Self::Pizza | Self::Cans | Self::Cat => 20,
            Self::Radio | Self::Books | Self::Cradle => 18,
            Self::Lamp => 16,
            Self::Cactus => 11,
        }
    }

    /// Draws it standing on `base`; what needs somebody awake is off when
    /// nobody works here.
    pub(super) fn draw(self, p: &mut Pixmap, (x, base): (i32, i32), frame: u64, awake: bool) {
        let beat = (frame % 2) as i32;
        let at = (x, base);
        match self {
            Self::Fern => fern(p, at),
            Self::Laptop => laptop(p, at, frame),
            Self::Paperwork => p.blocks(
                at,
                &[
                    (0, -2, 12, 2, PAPER),
                    (1, -4, 12, 2, PAPER_SHADE),
                    (0, -6, 12, 2, PAPER),
                    (2, -8, 12, 2, PAPER_SHADE),
                    (1, -10, 12, 2, PAPER),
                    (3, -12, 6, 2, BRICK[0]),
                ],
            ),
            Self::Aquarium => aquarium(p, at, frame),
            Self::LavaLamp => {
                let rise = [0, 1, 3, 5, 6, 5, 3, 1][(frame / 3 % 8) as usize];
                p.blocks(
                    at,
                    &[
                        (1, -3, 6, 3, STEEL[1]),
                        (1, -13, 6, 10, 0x4f2b52),
                        (2, -15, 4, 2, STEEL[1]),
                        (2, -6 - rise, 3, 3, 0xd9845c),
                        (4, -12 + rise, 2, 2, 0xd9845c),
                    ],
                );
            }
            Self::Duck => p.blocks(
                at,
                &[
                    (0, -4, 8, 4, 0xd4ac48),
                    (0, -2, 8, 2, 0xb08932),
                    (4, -8, 4, 4, 0xd4ac48),
                    (8, -6, 2, 2, 0xd97938),
                    (6, -8, 2, 2, INK),
                    (0, -6, 2, 2, 0xd4ac48),
                ],
            ),
            Self::Pizza => p.blocks(
                at,
                &[
                    (0, -4, 18, 4, WOOD[1]),
                    (0, -4, 18, 2, WOOD[0]),
                    (1, -8, 16, 4, WOOD[1]),
                    (1, -8, 16, 2, WOOD[0]),
                    (6, -6, 6, 2, BRICK[0]),
                ],
            ),
            Self::Radio => radio(p, at, frame, awake),
            Self::Lamp => {
                p.blocks(
                    at,
                    &[
                        (0, -2, 10, 2, STEEL[1]),
                        (4, -8, 2, 6, STEEL[0]),
                        (2, -12, 2, 4, STEEL[0]),
                        (4, -14, 4, 2, STEEL[0]),
                        (8, -14, 4, 2, PAPER),
                        (6, -12, 8, 2, PAPER_SHADE),
                    ],
                );
                if awake {
                    p.blocks(at, &[(8, -10, 4, 2, 0xe8d59b)]);
                }
            }
            Self::Cans => p.blocks(
                at,
                &[
                    (0, -7, 4, 7, LEAF[0]),
                    (0, -7, 4, 1, PAPER),
                    (5, -7, 4, 7, SKY[0]),
                    (5, -7, 4, 1, PAPER),
                    (2, -14, 4, 7, BRICK[0]),
                    (2, -14, 4, 1, PAPER),
                    (11, -4, 7, 4, SKY[0]),
                    (11, -4, 1, 4, PAPER),
                ],
            ),
            Self::Cat => sleeping_cat(p, at, COATS[(x as usize / 7) % COATS.len()], frame),
            Self::Books => p.blocks(
                at,
                &[
                    (0, -12, 3, 12, BRICK[0]),
                    (3, -13, 4, 13, SKY[1]),
                    (7, -11, 3, 11, LEAF[1]),
                    (10, -12, 3, 12, YELLOW),
                    (4, -10, 2, 1, PALE),
                    (13, -10, 3, 10, 0x6b5a8a),
                ],
            ),
            Self::Cactus => p.blocks(
                at,
                &[
                    (1, -5, 8, 5, BRICK[1]),
                    (3, -13, 4, 8, LEAF[1]),
                    (1, -10, 2, 3, LEAF[1]),
                    (7, -11, 2, 3, LEAF[1]),
                    (4, -12, 1, 6, LEAF[0]),
                    // It was invited to the party.
                    (3, -14, 4, 2, VIOLET),
                    (4, -16, 2, 2, YELLOW),
                ],
            ),
            Self::Cradle => {
                p.blocks(
                    at,
                    &[
                        (0, -14, 18, 2, STEEL[0]),
                        (0, -12, 2, 10, STEEL[0]),
                        (16, -12, 2, 10, STEEL[0]),
                        (0, -2, 18, 2, WOOD[1]),
                    ],
                );
                let outer = if (frame / 2).is_multiple_of(2) { 0 } else { 2 };
                for ball in 0..3 {
                    let at_rest = 5 + ball * (BALL_WIDTH + BALL_GAP);
                    let (x, y) = match (ball == outer && beat == 1, ball) {
                        (true, 0) => (at_rest - 1, -10),
                        (true, _) => (at_rest + 1, -10),
                        (false, _) => (at_rest, -8),
                    };
                    p.blocks(
                        at,
                        &[
                            (at_rest, -12, 1, 2, STEEL[1]),
                            (x, -10, 1, y + 10, STEEL[1]),
                            (x - BALL_WIDTH / 2, y, BALL_WIDTH, 4, PALE),
                        ],
                    );
                }
            }
        }
    }
}

fn fern(p: &mut Pixmap, (x, base): (i32, i32)) {
    p.blocks(
        (x, base),
        &[
            (7, -16, 2, 8, LEAF[0]),
            (2, -14, 2, 2, LEAF[0]),
            (4, -12, 2, 4, LEAF[0]),
            (12, -14, 2, 2, LEAF[0]),
            (10, -12, 2, 4, LEAF[0]),
            (0, -10, 4, 2, LEAF[1]),
            (12, -10, 4, 2, LEAF[1]),
            (4, -8, 8, 2, LEAF[1]),
            (3, -6, 10, 2, 0x8e6258),
            (4, -4, 8, 4, BRICK[1]),
        ],
    );
}

/// Somebody forgot to lock it: code scrolls by.
fn laptop(p: &mut Pixmap, (x, base): (i32, i32), frame: u64) {
    p.blocks(
        (x, base),
        &[
            (2, -12, 16, 10, STEEL[1]),
            (4, -10, 12, 6, SCREEN),
            (0, -2, 20, 2, STEEL[0]),
        ],
    );
    for row in 0..2 {
        let line = ((frame / 2 + row) % 7) as usize;
        let width = [8, 6, 10, 6, 4, 8, 6][line];
        let color = [0x8ec4b4, SKY[0], YELLOW, LEAF[0]][line % 4];
        p.rect((x + 4, base - 10 + row as i32 * 4), (width, 2), color);
    }
}

/// The fish that saw every incident.
fn aquarium(p: &mut Pixmap, (x, base): (i32, i32), frame: u64) {
    let swim = (frame / 2 % 8) as i32;
    let fish = 2 + swim.min(7 - swim) * 2;
    let tail = if swim < 4 { 0 } else { 4 };
    p.blocks(
        (x, base),
        &[
            (1, -12, 14, 12, 0x203f4f),
            (1, -12, 14, 2, STEEL[0]),
            (0, -10, 1, 8, STEEL[0]),
            (15, -10, 1, 8, STEEL[0]),
            (1, -2, 14, 2, WOOD[1]),
            (12, -8, 2, 6, LEAF[0]),
            (fish + 1, -8, 3, 2, 0xd97e3b),
            (fish + tail, -9 + (frame % 2) as i32, 1, 2, 0xd97e3b),
        ],
    );
}

/// Plays a hit from 1984.
fn radio(p: &mut Pixmap, (x, base): (i32, i32), frame: u64, awake: bool) {
    p.blocks(
        (x, base),
        &[
            (0, -8, 10, 8, BRICK[1]),
            (0, -8, 10, 2, BRICK[0]),
            (2, -6, 4, 4, DARK),
            (7, -6, 2, 2, YELLOW),
            (7, -2, 2, 2, PALE),
            (1, -12, 1, 4, STEEL[0]),
        ],
    );
    if awake {
        let bob = ((frame / 2) % 2) as i32 * 2;
        p.blocks(
            (x + 12, base - 16 + bob),
            &[
                (3, 0, 1, 10, VIOLET),
                (4, 2, 2, 2, VIOLET),
                (5, 4, 1, 2, VIOLET),
                (1, 8, 3, 2, VIOLET),
                (0, 10, 3, 2, VIOLET),
            ],
        );
    }
}

pub(super) fn sleeping_cat(p: &mut Pixmap, at: (i32, i32), coat: Rgb, frame: u64) {
    let dark = super::people::shade(coat, 65);
    let breath = (frame / 5 % 2) as i32;
    p.blocks(
        at,
        &[
            (1, -6 - breath, 14, 6 + breath, coat),
            (4, -6, 2, 3, dark),
            (8, -6, 2, 3, dark),
            (10, -8, 8, 6, coat),
            (10, -10, 2, 2, coat),
            (16, -10, 2, 2, coat),
            (12, -4, 2, 2, dark),
            (15, -4, 2, 2, dark),
            (0, -2, 8, 2, dark),
        ],
    );
}

/// The coat of the cat that belongs to `seed`.
pub(super) fn coat(seed: u64) -> Rgb {
    COATS[(seed % COATS.len() as u64) as usize]
}
