//! The people of the office: who each role is, how they look, and the pose
//! that shows what their agent is doing.

use super::pixmap::{Pixmap, Rgb};

/// The office position an agent's role maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::lean::tui::graph) enum Job {
    Manager,
    Assistant,
    ProjectManager,
    HumanResources,
    Developer,
    Consultant,
    Architect,
    Janitor,
    Tester,
    Security,
    Intern,
    Copywriter,
    Accountant,
    Warehouse,
    Designer,
    QualityInspector,
    Auditor,
}

impl Job {
    #[cfg(test)]
    pub(in crate::lean::tui::graph) const ALL: [Self; 17] = [
        Self::Manager,
        Self::Assistant,
        Self::ProjectManager,
        Self::HumanResources,
        Self::Developer,
        Self::Consultant,
        Self::Architect,
        Self::Janitor,
        Self::Tester,
        Self::Security,
        Self::Intern,
        Self::Copywriter,
        Self::Accountant,
        Self::Warehouse,
        Self::Designer,
        Self::QualityInspector,
        Self::Auditor,
    ];

    /// The title on the desk's name plate; at most 20 columns.
    pub(in crate::lean::tui::graph) fn title(self) -> &'static str {
        match self {
            Self::Manager => "Regional Manager",
            Self::Assistant => "Asst. to the Manager",
            Self::ProjectManager => "Project Manager",
            Self::HumanResources => "Human Resources",
            Self::Developer => "Developer",
            Self::Consultant => "Consultant",
            Self::Architect => "Architect",
            Self::Janitor => "Janitor",
            Self::Tester => "QA Tester",
            Self::Security => "Security Guard",
            Self::Intern => "Intern",
            Self::Copywriter => "Copywriter",
            Self::Accountant => "Accountant",
            Self::Warehouse => "Warehouse",
            Self::Designer => "Designer",
            Self::QualityInspector => "Quality Inspector",
            Self::Auditor => "Corporate Auditor",
        }
    }
}

/// What the person is seen doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::lean::tui::graph) enum Pose {
    Typing,
    Reading,
    Searching,
    /// Watching a command run.
    Watching,
    Browsing,
    Noting,
    Phoning,
    Thinking,
    HandUp,
    Panicking,
    Sipping,
    Sleeping,
    Laughing,
    Yelling,
    /// Something funny on the phone.
    Video,
    /// The chair is empty: gone home, or to the kitchen.
    Away,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hair {
    Slick,
    Parted,
    Messy,
    Buzz,
    Bald,
    Bob,
    Bun,
    Curly,
    Ponytail,
    Spiky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gear {
    None,
    Headphones,
    Cap,
    HardHat,
    Visor,
    Beret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Face {
    Plain,
    Glasses,
    Beard,
    Moustache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Top {
    Suit,
    ShirtAndTie,
    Hoodie,
    Cardigan,
    Turtleneck,
    Vest,
    Overalls,
    Polo,
}

struct Style {
    hair: Hair,
    hair_color: Rgb,
    skin: Rgb,
    gear: Gear,
    face: Face,
    top: Top,
    color: Rgb,
    accent: Rgb,
}

const SKIN: [Rgb; 5] = [0xf2c79b, 0xe0a878, 0xc68642, 0x8d5a34, 0xf6d5b5];
const HAIR: [Rgb; 6] = [0x2a1d17, 0x5a3825, 0xd9a441, 0x1c1c22, 0xa8481f, 0x7a4a2a];

fn style(job: Job, seed: u64) -> Style {
    use {Face as F, Gear as G, Hair as H, Job as J, Top as T};
    let of = |n: usize, shift: u32| ((seed >> shift) % n as u64) as usize;
    // Roles that appear many times differ in more than the color of the hair.
    let casual = [H::Messy, H::Bob, H::Buzz, H::Curly, H::Ponytail, H::Spiky][of(6, 7)];
    let bearded = matches!(casual, H::Messy | H::Buzz | H::Spiky);
    let face = match of(4, 11) {
        0 => F::Glasses,
        1 | 2 if bearded => F::Beard,
        _ => F::Plain,
    };
    let (hair, gear, face, top, color, accent) = match job {
        J::Manager => (H::Slick, G::None, F::Plain, T::Suit, 0x3c4a74, 0xc8393b),
        J::Assistant => (
            H::Parted,
            G::None,
            F::Glasses,
            T::ShirtAndTie,
            0xc9a23a,
            0x6b3f22,
        ),
        J::ProjectManager => (H::Bun, G::None, F::Glasses, T::Cardigan, 0x8a5fc0, 0xf2e6ff),
        J::HumanResources => (
            H::Buzz,
            G::None,
            F::Plain,
            T::ShirtAndTie,
            0xb9ad93,
            0x7d8a6a,
        ),
        J::Developer => {
            let colors = [0x2f8f6b, 0x3a6ea8, 0xa8503a, 0x5b5f6e];
            (
                casual,
                G::Headphones,
                face,
                T::Hoodie,
                colors[of(4, 15)],
                0xf08a3c,
            )
        }
        J::Consultant => (
            H::Slick,
            G::None,
            F::Beard,
            T::Turtleneck,
            0x33363f,
            0x8f98a8,
        ),
        J::Architect => (
            H::Bob,
            G::None,
            F::Glasses,
            T::Turtleneck,
            0x24506e,
            0x9fd0e8,
        ),
        J::Janitor => (
            H::Messy,
            G::Cap,
            F::Moustache,
            T::Overalls,
            0x4a78b8,
            0xd8d2c0,
        ),
        J::Tester => (casual, G::None, face, T::Polo, 0xc2577a, 0xffe3ec),
        J::Security => (
            H::Buzz,
            G::Cap,
            F::Moustache,
            T::ShirtAndTie,
            0x3d4f66,
            0x1b2430,
        ),
        J::Intern => (
            H::Spiky,
            G::None,
            F::Plain,
            T::ShirtAndTie,
            0xdfe7ef,
            0x3fa7d6,
        ),
        J::Copywriter => (
            H::Ponytail,
            G::None,
            F::Glasses,
            T::Cardigan,
            0xb5603c,
            0xf3e3c8,
        ),
        J::Accountant => (
            H::Bald,
            G::Visor,
            F::Glasses,
            T::ShirtAndTie,
            0xe4e0d2,
            0x3f7d4e,
        ),
        J::Warehouse => (H::Buzz, G::HardHat, F::Beard, T::Vest, 0xe8772e, 0xf6f08a),
        J::Designer => (
            H::Bob,
            G::Beret,
            F::Plain,
            T::Turtleneck,
            0x1f9e93,
            0xf6c945,
        ),
        J::QualityInspector => (H::Curly, G::None, face, T::Cardigan, 0xd08a2e, 0xfff3d6),
        J::Auditor => (H::Bald, G::None, F::Moustache, T::Suit, 0x5a2f3c, 0xd9c27a),
    };
    let hair_color = match job {
        J::Auditor | J::Accountant => 0xb9bcc4,
        J::Designer => 0xe0559b,
        J::Assistant => 0x4a2f1c,
        _ => HAIR[of(HAIR.len(), 0)],
    };
    Style {
        hair,
        hair_color,
        skin: SKIN[of(SKIN.len(), 3)],
        gear,
        face,
        top,
        color,
        accent,
    }
}

pub(super) fn shade(color: Rgb, percent: u32) -> Rgb {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        out | ((((color >> shift) & 0xff) * percent / 100).min(255) << shift)
    })
}

/// 16x16: ears at the sides, the eyes in rows 6 to 9.
const HEAD: [&str; 16] = [
    "................",
    "................",
    "...ssssssssss...",
    "..ssssssssssss..",
    "..ssssssssssss..",
    "..ssssssssssss..",
    "..ssssssssssss..",
    ".SssssssssssssS.",
    ".SssssssssssssS.",
    "..ssssssssssss..",
    "..sssssSSsssss..",
    "..ssssssssssss..",
    "..ssssssssssss..",
    "...ssssssssss...",
    "....SSSSSSSS....",
    "......SSSS......",
];

fn hair_art(hair: Hair) -> &'static [&'static str] {
    match hair {
        Hair::Slick => &[
            "....hhhhhhhhh...",
            "..hhhhhhhhhhhh..",
            ".hhhHHhhhhhhhhh.",
            ".hhHhhhhhhhhhhh.",
            ".hh..hhhhhhhhhh.",
            ".hh.........hhh.",
            ".h...........hh.",
        ],
        Hair::Parted => &[
            "...hhhhHHhhhh...",
            ".hhhhhhHHhhhhhh.",
            ".hhhhhh..hhhhhh.",
            ".hhhhh....hhhhh.",
            ".hhhh......hhhh.",
            ".hh..........hh.",
            ".hh..........hh.",
            ".hh..........hh.",
        ],
        Hair::Messy => &[
            "..h.hhh.hhh.hh..",
            ".hhhhhhhhhhhhhh.",
            "hhhhhHhhhhhHhhhh",
            ".hhhhhhhhhhhhhh.",
            ".hhh.hhh.hh.hhh.",
            ".hh...h......hh.",
            ".h............h.",
        ],
        Hair::Buzz => &[
            "................",
            "....hhhhhhhh....",
            "..hhhhhhhhhhhh..",
            "..hhhhhhhhhhhh..",
            "..h..........h..",
            "..h..........h..",
        ],
        Hair::Bald => &[
            "................",
            "................",
            ".....ww.........",
            "....w...........",
            ".h............h.",
            ".hh..........hh.",
            ".hh..........hh.",
            ".hh..........hh.",
            ".hh..........hh.",
        ],
        Hair::Bob => &[
            "...hhhhhhhhhh...",
            ".hhhhhhhhhhhhhh.",
            "hhhhhhhhhhhhhhhh",
            "hhhhHhhhhhhhhhhh",
            "hhh..hhhhhhhhhhh",
            "hhh.......hhhhhh",
            "hh...........hhh",
            "hh............hh",
            "hh............hh",
            "hh............hh",
            "hhh..........hhh",
            "hhh..........hhh",
            "hhhh........hhhh",
            ".hh..........hh.",
        ],
        Hair::Bun => &[
            "......hhhh......",
            ".....hhHHhh.....",
            "...hhhhhhhhhh...",
            "..hhhhhhhhhhhh..",
            ".hhhhHhhhhHhhhh.",
            ".hh..........hh.",
            ".h............h.",
        ],
        Hair::Curly => &[
            "..hhhhhhhhhhhh..",
            ".hhHhhhHhhhHhhh.",
            "hhhhhhhhhhhhhhhh",
            "hHhhhHhhhHhhhhHh",
            "hhhhhhhhhhhhhhhh",
            "hhh.hh....hh.hhh",
            "hHh..........hHh",
            "hhh..........hhh",
            "hhh..........hhh",
            "hHh..........hHh",
            ".hh..........hh.",
        ],
        Hair::Ponytail => &[
            "...hhhhhhhhhh...",
            "..hhhhhhhhhhhhh.",
            ".hhhHhhhhhhhhhhh",
            ".hhhhhhhhhhhhhhh",
            ".hh....hhhhhhhhh",
            ".h.........hhhHh",
            "..............hh",
            "..............hh",
            "..............hh",
            "..............hh",
            "..............hh",
            "..............h.",
        ],
        Hair::Spiky => &[
            "..h..hh..hh..h..",
            "..hh.hhh.hhh.hh.",
            ".hhhhhhhhhhhhhh.",
            ".hhhhhhhhhhhhhh.",
            "..hhhhhhhhhhhh..",
            "..h.h.hh.h.h.h..",
        ],
    }
}

/// 26 columns; the last row repeats down to the desk.
fn top_art(top: Top) -> &'static [&'static str] {
    match top {
        Top::Suit => &[
            "........ccwwaawwcc........",
            "....ccccccwwaawwcccccc....",
            "..cccccccccwaawccccccccc..",
            ".ccccccccccCaaCcccccccccc.",
            ".cccCcccccccaacccccccCccc.",
            "ccccCcccccccaacccccccCcccc",
            "ccccCccccccCaaCccccccCcccc",
            "ccccCcccccccCCcccccccCcccc",
        ],
        Top::ShirtAndTie => &[
            "........wwcwaawcww........",
            "....ccccccccaacccccccc....",
            "..ccccccccccaacccccccccc..",
            ".cccccccccccaaccccccccccc.",
            ".cccCcccccccaacccccccCccc.",
            "ccccCccccccaaaaccccccCcccc",
            "ccccCccccccaaaaccccccCcccc",
            "ccccCcccccccaacccccccCcccc",
        ],
        Top::Hoodie => &[
            "......CCCCCCCCCCCCCC......",
            "....cCCCcccccccccCCCCc....",
            "..ccccCCCcccccccCCCccccc..",
            ".cccccccwCCCCCCCwcccccccc.",
            ".cccCcccwcccccccwccccCccc.",
            "ccccCcccwcccccccwccccCcccc",
            "ccccCccccccccccccccccCcccc",
        ],
        Top::Cardigan => &[
            "........ccaaaaaacc........",
            "....ccccccaaaaaacccccc....",
            "..cccccccccaaaaccccccccc..",
            ".ccccccccccaaaacccccccccc.",
            ".cccCccccccCaaCccccccCccc.",
            "ccccCccccccCaaCccccccCcccc",
            "ccccCcccccccCwcccccccCcccc",
            "ccccCcccccccCccccccccCcccc",
        ],
        Top::Turtleneck => &[
            ".........CccccccC.........",
            "....ccccccCCCCCCcccccc....",
            "..cccccccccccccccccccccc..",
            ".cccccccccccccccccccccccc.",
            ".cccCccccccccccccccccCccc.",
            "ccccCccccccccccccccccCcccc",
        ],
        Top::Vest => &[
            "........ggcccccccg........",
            "....ggaacccccccccaaggg....",
            "..ggggaacccccccccaaggggg..",
            ".gggggaacccccccccaagggggg.",
            ".gggCgaacccccccccaagggCgg.",
            "ggggCgaaaaaaaaaaaaaagCgggg",
            "ggggCgaaaaaaaaaaaaaagCgggg",
            "ggggCgaacccccccccaagCgggg.",
        ],
        Top::Overalls => &[
            "........aaaaaaaaaa........",
            "....aaccaaaaaaaaaaccaa....",
            "..aaaaccaaaaaaaaaaccaaaa..",
            ".aaaaaccaaaaaaaaaaccaaaaa.",
            ".aaaCaccccccccccccccaCaaa.",
            "aaaaCawccccccccccccwaCaaaa",
            "aaaaCaccccCCCCCCccccaCaaaa",
            "aaaaCaccccCccccCccccaCaaaa",
        ],
        Top::Polo => &[
            "........aaaassaaaa........",
            "....ccccccaassaacccccc....",
            "..ccccccccccaacccccccccc..",
            ".cccccccccccaaccccccccccc.",
            ".cccCccccccccccccccccCccc.",
            "ccccCccccccccccccccccCcccc",
        ],
    }
}

/// Where the 16-pixel head of a seated person sits in the sprite.
const HEAD_AT: (i32, i32) = (18, 2);
const TORSO_AT: (i32, i32) = (13, 17);

/// Draws the person above the desk line; `frame` counts animation steps.
pub(super) fn seated(picture: &mut Pixmap, job: Job, pose: Pose, seed: u64, frame: u64) {
    let style = style(job, seed);
    let (hx, mut hy) = HEAD_AT;
    if pose == Pose::Sleeping {
        // The head sinks a whole cell row, so its colors stay in their cells.
        hy += 8;
    }
    torso(picture, TORSO_AT, 12, &style);
    head(picture, (hx, hy), &style, pose, seed, frame);
    arms(picture, &style, pose, frame);
}

fn torso(picture: &mut Pixmap, (x, y): (i32, i32), rows: usize, style: &Style) {
    let art = top_art(style.top);
    let ink = |letter| match letter {
        b'c' => Some(style.color),
        b'C' => Some(shade(style.color, 72)),
        b'a' => Some(style.accent),
        b'w' => Some(0xf4f6f8),
        b'g' => Some(0x4a5568),
        b's' => Some(style.skin),
        _ => None,
    };
    for row in 0..rows {
        let line = art[row.min(art.len() - 1)];
        picture.stamp((x, y + row as i32), &[line], ink);
    }
}

fn head(
    picture: &mut Pixmap,
    (x, y): (i32, i32),
    style: &Style,
    pose: Pose,
    seed: u64,
    frame: u64,
) {
    let shadow = shade(style.skin, 78);
    picture.stamp((x, y), &HEAD, |letter| match letter {
        b's' => Some(style.skin),
        b'S' => Some(shadow),
        _ => None,
    });
    if style.face == Face::Beard {
        let beard = shade(style.hair_color, 90);
        picture.stamp(
            (x, y + 9),
            &[
                "..h..........h..",
                "..hh........hh..",
                "..hhhhhhhhhhhh..",
                "..hhhh....hhhh..",
                "...hhhhhhhhhh...",
                "....hhhhhhhh....",
            ],
            |letter| (letter == b'h').then_some(beard),
        );
    }
    let dark = 0x1d1a22;
    eyes(picture, (x, y), style, pose, seed, frame);
    let mouth = match pose {
        Pose::Panicking => (6, 3),
        Pose::Laughing => (8, 3),
        Pose::Yelling => (8, 2 + (frame % 2) as i32 * 2),
        Pose::Video => (6, 1),
        Pose::Phoning if frame.is_multiple_of(2) => (3, 2),
        Pose::HandUp | Pose::Sleeping => (2, 2),
        _ => (4, 1),
    };
    let color = if pose == Pose::Thinking {
        shadow
    } else {
        0x8c3b35
    };
    picture.rect(
        (x + 8 - mouth.0 / 2, y + 12 - i32::from(mouth.1 > 3)),
        mouth,
        color,
    );
    if matches!(pose, Pose::Laughing | Pose::Yelling) {
        picture.rect((x + 5, y + 12 - i32::from(mouth.1 > 3)), (6, 1), 0xf4f6f8);
    }
    if style.face == Face::Moustache {
        picture.rect((x + 4, y + 11), (8, 1), shade(style.hair_color, 85));
        picture.rect((x + 3, y + 12), (2, 1), shade(style.hair_color, 85));
        picture.rect((x + 11, y + 12), (2, 1), shade(style.hair_color, 85));
    }
    picture.stamp((x, y), hair_art(style.hair), |letter| match letter {
        b'h' => Some(style.hair_color),
        b'H' => Some(shade(style.hair_color, 70)),
        b'w' => Some(shade(style.skin, 115)),
        _ => None,
    });
    if style.face == Face::Glasses {
        for left in [x + 3, x + 9] {
            picture.rect((left, y + 5), (4, 1), dark);
            picture.rect((left, y + 10), (4, 1), dark);
            picture.rect((left - 1, y + 6), (1, 4), dark);
            picture.rect((left + 4, y + 6), (1, 4), dark);
        }
    }
    gear(picture, (x, y), style);
}

fn eyes(
    picture: &mut Pixmap,
    (x, y): (i32, i32),
    style: &Style,
    pose: Pose,
    seed: u64,
    frame: u64,
) {
    let dark = 0x1d1a22;
    let closed = matches!(pose, Pose::Sleeping | Pose::Sipping)
        // A blink now and then, not everyone at once.
        || frame.wrapping_add(seed).is_multiple_of(19);
    let brow = shade(style.hair_color, 80);
    let worried = matches!(pose, Pose::HandUp | Pose::Panicking);
    for (index, left) in [x + 4, x + 10].into_iter().enumerate() {
        if pose == Pose::Laughing {
            // Eyes pressed shut: two little roofs.
            let ink = shade(style.skin, 35);
            picture.rect((left, y + 7), (2, 1), ink);
            picture.set(left - 1, y + 8, ink);
            picture.set(left + 2, y + 8, ink);
            continue;
        }
        if closed {
            picture.rect((left, y + 8), (2, 1), shade(style.skin, 45));
            continue;
        }
        if style.face != Face::Glasses {
            let lift = i32::from(worried);
            let inner = if index == 0 { left + 1 } else { left };
            picture.rect((left - i32::from(index == 0), y + 5), (3, 1), brow);
            picture.set(inner, y + 5 - lift, brow);
        }
        if pose == Pose::Yelling {
            let (out, inn) = if index == 0 {
                (left - 1, left + 1)
            } else {
                (left + 1, left - 1)
            };
            picture.rect((out.min(left), y + 4), (2, 1), 0x2a1512);
            picture.rect((inn.min(left), y + 5), (2, 1), 0x2a1512);
        }
        picture.rect((left, y + 6), (2, 4), 0xffffff);
        let (column, row) = match pose {
            Pose::Thinking => (1, 0),
            Pose::Reading | Pose::Noting => ((frame / 2 % 2) as i32, 2),
            Pose::Typing | Pose::Watching | Pose::Browsing => (1, 1),
            Pose::Phoning => (0, 1),
            _ => (1 - index as i32, 1),
        };
        picture.rect((left + column, y + 6 + row), (1, 2), dark);
    }
}

fn gear(picture: &mut Pixmap, (x, y): (i32, i32), style: &Style) {
    match style.gear {
        Gear::None => {}
        Gear::Headphones => {
            picture.rect((x + 3, y - 1), (10, 1), 0x3a3f4b);
            picture.rect((x + 1, y), (3, 1), 0x3a3f4b);
            picture.rect((x + 12, y), (3, 1), 0x3a3f4b);
            for side in [x - 1, x + 14] {
                picture.rect((side, y + 1), (2, 5), 0x3a3f4b);
                picture.rect((side, y + 6), (3, 5), style.accent);
            }
        }
        Gear::Cap => {
            picture.rect((x + 2, y - 1), (12, 4), shade(style.color, 80));
            picture.rect((x + 1, y + 2), (14, 1), shade(style.color, 80));
            picture.rect((x, y + 3), (16, 1), shade(style.color, 50));
            picture.rect((x + 7, y), (2, 2), 0xf0c848);
        }
        Gear::HardHat => {
            picture.rect((x + 3, y - 1), (10, 2), 0xf5c518);
            picture.rect((x + 2, y + 1), (12, 2), 0xf5c518);
            picture.rect((x + 7, y - 2), (2, 5), 0xffe27a);
            picture.rect((x, y + 3), (16, 1), 0xc99a10);
        }
        Gear::Visor => {
            picture.rect((x + 2, y + 2), (12, 1), 0x2c5e3a);
            picture.rect((x, y + 3), (16, 2), 0x55b873);
        }
        Gear::Beret => {
            picture.rect((x + 1, y - 1), (13, 3), 0xc23b4b);
            picture.rect((x, y + 1), (16, 2), 0xa52f3e);
            picture.rect((x + 9, y - 2), (2, 1), 0xa52f3e);
        }
    }
}

pub(super) fn mug(picture: &mut Pixmap, (x, y): (i32, i32), color: Rgb) {
    picture.rect((x, y), (5, 5), color);
    picture.rect((x + 1, y), (3, 1), 0x5b3420);
    picture.set(x - 1, y + 1, color);
    picture.set(x - 2, y + 2, color);
    picture.set(x - 1, y + 3, color);
}

/// Arms, hands and what they hold. The desk is drawn later and hides
/// whatever hangs below its edge.
fn arms(picture: &mut Pixmap, style: &Style, pose: Pose, frame: u64) {
    let step = (frame % 2) as i32;
    let sleeve = shade(style.color, 86);
    let skin = style.skin;
    let hand = |picture: &mut Pixmap, at| picture.rect(at, (4, 3), skin);
    match pose {
        Pose::Typing | Pose::Browsing | Pose::Watching | Pose::Thinking | Pose::Noting => {
            picture.rect((17, 26), (18, 2), 0x23262e);
            for x in (18..34).step_by(2) {
                picture.set(x, 26, 0x4b515e);
            }
        }
        _ => {}
    }
    match pose {
        Pose::Typing => {
            picture.rect((15, 23), (5, 3), sleeve);
            picture.rect((32, 23), (5, 3), sleeve);
            hand(picture, (19, 23 + step));
            hand(picture, (29, 24 - step));
        }
        Pose::Browsing => {
            picture.rect((15, 23), (5, 3), sleeve);
            hand(picture, (19, 24));
            picture.rect((33, 23), (4, 3), sleeve);
            picture.rect((35, 26), (4, 2), 0xe6e9ee);
            hand(picture, (35 + step, 23));
        }
        Pose::Watching => {
            // Arms folded: nothing to do until the command ends.
            picture.rect((16, 21), (20, 4), sleeve);
            picture.rect((16, 23), (20, 1), shade(style.color, 60));
            hand(picture, (15, 20));
            hand(picture, (33, 22));
        }
        Pose::Reading => {
            picture.rect((18, 18), (16, 11), 0xf3f1e7);
            for (row, width) in [(20, 12), (22, 10), (24, 12), (26, 7)] {
                picture.rect((20, row), (width, 1), 0x9aa0a8);
            }
            hand(picture, (15, 22));
            hand(picture, (33, 22));
        }
        Pose::Searching => {
            // A magnifier over one eye, which grows behind the glass.
            let x = 26 + step;
            picture.rect((x, 6), (8, 8), 0x3a3f4b);
            picture.rect((x + 1, 7), (6, 6), 0xd8f0ff);
            picture.rect((x + 3, 9), (3, 3), 0x1d1a22);
            picture.rect((x + 8, 14), (2, 5), 0x8a5a2b);
            picture.rect((x + 9, 19), (4, 8), sleeve);
            hand(picture, (x + 8, 17));
        }
        Pose::Noting => {
            picture.rect((26, 22), (9, 6), 0xf7e27a);
            picture.rect((27, 24), (5, 1), 0xa8903a);
            hand(picture, (32 + step, 23));
            picture.rect((31 + step, 20), (1, 4), 0x2c6fd1);
            hand(picture, (19, 24));
        }
        Pose::Phoning => {
            picture.rect((33, 8), (3, 8), 0x23262e);
            picture.rect((32, 7), (2, 3), 0x23262e);
            picture.rect((32, 14), (2, 3), 0x23262e);
            hand(picture, (34, 11));
            picture.rect((35, 14), (4, 9), sleeve);
        }
        Pose::Thinking => {
            hand(picture, (27, 16));
            picture.rect((29, 19), (4, 4), sleeve);
            picture.rect((31, 22), (5, 5), sleeve);
            hand(picture, (19, 24));
        }
        Pose::HandUp => {
            let y = 3 - step;
            picture.rect((9, y + 5), (5, 16), style.color);
            picture.rect((9, y + 5), (1, 16), shade(style.color, 72));
            picture.rect((9, y + 1), (5, 4), skin);
            picture.rect((9, y - 1), (1, 2), skin);
            picture.rect((11, y - 2), (1, 3), skin);
            picture.rect((13, y - 1), (1, 2), skin);
        }
        Pose::Panicking => {
            for (arm, palm) in [(11, 15), (37, 33)] {
                picture.rect((arm, 7), (4, 14), style.color);
                hand(picture, (palm, 4 + step));
            }
        }
        Pose::Sipping => {
            mug(picture, (23, 14), 0xf0f3f7);
            picture.rect((28, 15), (3, 4), skin);
            picture.rect((30, 18), (5, 6), sleeve);
        }
        Pose::Sleeping => {
            picture.rect((13, 24), (26, 4), sleeve);
            hand(picture, (17, 25));
        }
        Pose::Laughing => {
            hand(picture, (22, 24 + step));
            picture.rect((15, 23), (7, 3), sleeve);
            picture.rect((33, 23), (5, 3), sleeve);
            hand(picture, (31, 25 - step));
        }
        Pose::Yelling => {
            picture.rect((14, 22), (5, 4), sleeve);
            hand(picture, (16, 25));
            picture.rect((36, 9 + step), (4, 12), sleeve);
            hand(picture, (36, 6 + step));
        }
        Pose::Video => {
            picture.rect((23, 20), (7, 8), 0x23262e);
            picture.rect(
                (24, 21),
                (5, 6),
                [0x59c2ff, 0xf07178, 0xaad94c][(frame / 3 % 3) as usize],
            );
            hand(picture, (20, 24));
            hand(picture, (29, 24));
        }
        Pose::Away => {}
    }
}
