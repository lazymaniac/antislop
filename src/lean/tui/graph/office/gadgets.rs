//! What piles up on a desk beside the monitor. It belongs to a person, so it
//! keeps its colors; most of it moves while its owner works.

use super::pixmap::{Pixmap, Rgb};

const WOOD: [Rgb; 2] = [0xb58358, 0x8d6948];
const STEEL: [Rgb; 2] = [0x7e8c8e, 0x566063];
const LEAF: [Rgb; 2] = [0x7fa045, 0x4d6630];
const SKY: [Rgb; 2] = [0x4a9cc9, 0x2c5770];
const BRICK: [Rgb; 2] = [0xc4675a, 0x78433b];
const PAPER: Rgb = 0xc9d3d0;
const PALE: Rgb = 0xe7edeb;
const YELLOW: Rgb = 0xe9c593;
const VIOLET: Rgb = 0xd2a6ff;
const DARK: Rgb = 0x23282e;
const SCREEN: Rgb = 0x0b1013;
const INK: Rgb = 0x1d1a22;
const COATS: [Rgb; 5] = [0xc68f5d, 0x7e8c8e, 0xd9cdb8, 0xa8663c, 0x4a4f5c];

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
            Self::Radio | Self::Books => 18,
            Self::Lamp | Self::Cradle => 16,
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
                    (1, -4, 12, 2, 0x9aa6a5),
                    (0, -6, 12, 2, PAPER),
                    (2, -8, 12, 2, 0x9aa6a5),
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
                        (1, -13, 6, 10, 0x5a2f5c),
                        (2, -15, 4, 2, STEEL[1]),
                        (2, -6 - rise, 3, 3, 0xf29668),
                        (4, -12 + rise, 2, 2, 0xf29668),
                    ],
                );
            }
            Self::Duck => p.blocks(
                at,
                &[
                    (0, -5, 10, 5, 0xe8c04a),
                    (5, -10, 5, 5, 0xe8c04a),
                    (10, -8, 2, 2, 0xff8f40),
                    (8, -9, 1, 1, INK),
                    (0, -6, 2, 2, 0xe8c04a),
                ],
            ),
            Self::Pizza => p.blocks(
                at,
                &[
                    (0, -3, 18, 3, WOOD[1]),
                    (0, -4, 18, 1, WOOD[0]),
                    (1, -7, 17, 3, WOOD[1]),
                    (1, -8, 17, 1, WOOD[0]),
                    (6, -6, 6, 1, BRICK[0]),
                ],
            ),
            Self::Radio => radio(p, at, frame, awake),
            Self::Lamp => {
                p.blocks(
                    at,
                    &[
                        (2, -1, 7, 1, STEEL[0]),
                        (5, -9, 1, 8, STEEL[0]),
                        (5, -12, 6, 3, BRICK[0]),
                        (9, -13, 5, 5, BRICK[0]),
                    ],
                );
                if awake {
                    p.blocks(
                        at,
                        &[
                            (9, -8, 5, 1, 0xffe9b0),
                            (8, -7, 7, 2, 0x8a7a55),
                            (7, -5, 9, 5, 0x5e543f),
                        ],
                    );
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
                    (3, -15, 4, 2, VIOLET),
                    (4, -17, 2, 2, YELLOW),
                ],
            ),
            Self::Cradle => {
                p.blocks(
                    at,
                    &[
                        (0, -11, 14, 1, STEEL[0]),
                        (0, -11, 1, 11, STEEL[0]),
                        (13, -11, 1, 11, STEEL[0]),
                        (0, -1, 14, 1, WOOD[1]),
                    ],
                );
                let outer = if (frame / 2).is_multiple_of(2) { 0 } else { 3 };
                for ball in 0..4 {
                    let swing = i32::from(ball == outer) * beat;
                    let push = if outer == 0 { -2 } else { 2 };
                    let left = 4 + ball * 2 + swing * push;
                    p.blocks(at, &[(left, -5 - swing, 1, 2, PALE)]);
                }
            }
        }
    }
}

fn fern(p: &mut Pixmap, (x, base): (i32, i32)) {
    let art = [
        "....l....l......",
        ".l..ll..ll..l...",
        ".ll..ld.dl.ll...",
        "..ll.ld.dllld...",
        "l..lldd.ddl...l.",
        "ll..ddddd...lll.",
        ".lldd.dd..ddl...",
        "...ddddddddd....",
        ".....dddd.......",
        "......dd........",
    ];
    p.stamp((x, base - 16), &art, |letter| match letter {
        b'l' => Some(LEAF[0]),
        b'd' => Some(LEAF[1]),
        _ => None,
    });
    p.blocks(
        (x, base),
        &[(3, -7, 9, 2, 0x8e655e), (4, -5, 7, 5, BRICK[1])],
    );
}

/// Somebody forgot to lock it: code scrolls by.
fn laptop(p: &mut Pixmap, (x, base): (i32, i32), frame: u64) {
    p.blocks(
        (x, base),
        &[
            (1, -12, 18, 11, DARK),
            (2, -11, 16, 9, SCREEN),
            (0, -1, 20, 1, STEEL[0]),
        ],
    );
    for row in 0..4 {
        let line = ((frame / 2 + row) % 7) as usize;
        let width = [9, 5, 12, 7, 3, 10, 6][line];
        let color = [0xa4dfcc, SKY[0], YELLOW, LEAF[0]][line % 4];
        let at = (x + 3 + line as i32 % 3, base - 10 + row as i32 * 2);
        p.rect(at, (width, 1), color);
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
            (1, -12, 14, 12, 0x24485a),
            (1, -12, 14, 1, 0xa1b1b3),
            (0, -11, 1, 10, STEEL[0]),
            (15, -11, 1, 10, STEEL[0]),
            (1, -2, 14, 2, WOOD[1]),
            (12, -7, 1, 5, LEAF[0]),
            (fish + 1, -8, 3, 2, 0xff8f40),
            (fish + tail, -9 + (frame % 2) as i32, 1, 2, 0xff8f40),
        ],
    );
}

/// Plays a hit from 1984.
fn radio(p: &mut Pixmap, (x, base): (i32, i32), frame: u64, awake: bool) {
    p.blocks(
        (x, base),
        &[
            (0, -9, 16, 9, BRICK[1]),
            (0, -9, 16, 1, BRICK[0]),
            (2, -7, 5, 5, DARK),
            (3, -6, 3, 3, STEEL[0]),
            (9, -7, 5, 2, YELLOW),
            (9, -3, 2, 1, PALE),
            (12, -3, 2, 1, PALE),
            (14, -15, 1, 6, STEEL[0]),
        ],
    );
    if awake {
        let up = (frame % 6) as i32;
        p.blocks(
            (x + 3 + up, base - 14 - up),
            &[
                (0, 0, 1, 4, VIOLET),
                (1, 0, 2, 1, VIOLET),
                (-1, 3, 2, 2, VIOLET),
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
            (1, -5 - breath, 14, 5 + breath, coat),
            (4, -5, 1, 3, dark),
            (7, -5, 1, 3, dark),
            (10, -7, 8, 6, coat),
            (10, -9, 2, 2, coat),
            (16, -9, 2, 2, coat),
            (12, -4, 2, 1, dark),
            (15, -4, 2, 1, dark),
            (0, -1, 9, 1, dark),
        ],
    );
}

/// The coat of the cat that belongs to `seed`.
pub(super) fn coat(seed: u64) -> Rgb {
    COATS[(seed % COATS.len() as u64) as usize]
}
