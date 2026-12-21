//! Optional "office" look of a graph card: the agent as a pixel-art office
//! worker. Pure data: a 12x12 pixel grid per persona and frame, painted two
//! pixels per terminal cell with `▀` (foreground = upper pixel, background =
//! lower pixel). Nothing here grows with the graph; a sprite is built for the
//! cards that are on screen only.

pub(super) const SPRITE_W: usize = 12;
pub(super) const SPRITE_H: usize = 12;
/// Terminal rows a sprite occupies (two pixels per row).
pub(super) const SPRITE_ROWS: usize = SPRITE_H / 2;

pub(super) type Px = Option<(u8, u8, u8)>;
pub(super) type Sprite = [[Px; SPRITE_W]; SPRITE_H];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Orchestrator,
    Planner,
    Worker,
    Reviewer,
    Auditor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mood {
    Working,
    Review,
    Blocked,
    Done,
    Idle,
    Failed,
    Paused,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Persona {
    pub(super) look: Look,
    pub(super) mood: Mood,
    /// Review rounds so far: one coffee mug each, at most three.
    pub(super) round: u64,
    /// Open comments: sticky notes on the laptop, at most three.
    pub(super) notes: usize,
    pub(super) tired: bool,
    /// Stable per card: picks hair and skin.
    pub(super) seed: u64,
}

const BASE: [&str; SPRITE_H] = [
    "...hhhhhh...",
    "..hhhhhhhh..",
    "..hssssssh..",
    "..hsKssKsh..",
    "...ssssss...",
    "....ssss....",
    "..cccccccc..",
    ".cccccccccc.",
    ".cccccccccc.",
    "dddddddddddd",
    "dDDDDDDDDDDd",
    "dl........ld",
];

const HAIR: [u32; 5] = [0xe0b84a, 0x3b2a20, 0xa0522d, 0x1f1f1f, 0xb5451b];
const SKIN: [u32; 4] = [0xf1c27d, 0xc68642, 0x8d5524, 0xe0ac69];
const NOTES: [u32; 3] = [0xf7d154, 0xff8fb1, 0x7ee0a3];

fn rgb(hex: u32) -> Px {
    Some(((hex >> 16) as u8, (hex >> 8) as u8, hex as u8))
}

fn darken((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    let d = |v: u8| (f32::from(v) * 0.78) as u8;
    (d(r), d(g), d(b))
}

fn shirt(look: Look) -> u32 {
    match look {
        Look::Orchestrator => 0x2d3a5a,
        Look::Planner => 0x6b4fa0,
        Look::Worker => 0x2f8f5b,
        Look::Reviewer => 0xb5762a,
        Look::Auditor => 0x7a2f3a,
    }
}

/// The laptop logo is the status light: two frames per mood.
fn logo(mood: Mood) -> [u32; 2] {
    match mood {
        Mood::Working => [0x3fb950, 0x1f6f33],
        Mood::Review => [0xd29922, 0x7a5a14],
        Mood::Blocked => [0xf85149, 0xff9b94],
        Mood::Done => [0x58a6ff, 0x58a6ff],
        Mood::Idle => [0x30363d, 0x30363d],
        Mood::Failed => [0xf85149, 0x7a1f1a],
        Mood::Paused => [0x6e7681, 0x30363d],
    }
}

pub(super) fn sprite(persona: &Persona, frame: u8) -> Sprite {
    let f = usize::from(frame & 1);
    let Persona {
        look, mood, seed, ..
    } = *persona;
    let hair = rgb(if look == Look::Auditor {
        0xb8b8b8
    } else {
        HAIR[(seed % 5) as usize]
    });
    let skin = rgb(SKIN[((seed >> 3) % 4) as usize]);
    let closed = matches!(mood, Mood::Idle | Mood::Paused);
    let eye = if closed {
        skin.map(darken)
    } else {
        rgb(0x1b1b24)
    };
    let shirt_color = rgb(shirt(look));
    let mut g: Sprite = [[None; SPRITE_W]; SPRITE_H];
    for (y, row) in BASE.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            g[y][x] = match ch {
                b'h' => hair,
                b's' => skin,
                b'K' => eye,
                b'c' => shirt_color,
                b'd' => rgb(0xa8713a),
                b'D' => rgb(0x8a5a2b),
                b'l' => rgb(0x5e3d1c),
                _ => None,
            };
        }
    }
    let mut put = |x: usize, y: usize, color: Px| {
        if x < SPRITE_W && y < SPRITE_H {
            g[y][x] = color;
        }
    };
    let working = mood == Mood::Working;

    // Laptop seen from behind; its logo is the status light.
    for x in 3..=8 {
        put(x, 7, rgb(0x8b949e));
        put(x, 8, rgb(0x8b949e));
    }
    let light = rgb(logo(mood)[f]);
    put(5, 8, light);
    put(6, 8, light);
    for (i, (x, y)) in [(3, 7), (8, 7), (3, 8)]
        .into_iter()
        .enumerate()
        .take(persona.notes.min(3))
    {
        put(x, y, rgb(NOTES[i]));
    }
    // Typing hands.
    put(2, if working { 8 + f } else { 9 }, skin);
    put(9, if working { 9 - f } else { 9 }, skin);
    // One mug per round; the top one is full unless the agent sleeps.
    let mugs = persona.round.clamp(1, 3) as usize;
    for i in 0..mugs {
        let full = i == mugs - 1 && mood != Mood::Idle;
        put(0, 8 - i, rgb(if full { 0x6b3a1e } else { 0xf0f6fc }));
    }
    if working && f == 1 {
        put(0, 8 - mugs, rgb(0x6e7681));
    }
    if persona.tired {
        put(4, 4, rgb(0xa07a8c));
        put(7, 4, rgb(0xa07a8c));
    }

    match look {
        Look::Orchestrator => {
            put(4, 6, rgb(0xe6edf3));
            put(7, 6, rgb(0xe6edf3));
            put(5, 6, rgb(0xc0392b));
            put(6, 6, rgb(0xc0392b));
            put(11, 8, rgb(0xf0f6fc));
            if f == 1 {
                put(11, 7, rgb(0x6e7681));
            }
        }
        Look::Planner => {
            for x in [3, 5, 6, 8] {
                put(x, 3, rgb(0xf0f6fc));
            }
            put(10, 8, rgb(0x79c0ff));
            put(11, 8, rgb(0x79c0ff));
            put(11, 7, rgb(0x79c0ff));
        }
        Look::Worker => {
            for x in 3..=8 {
                put(x, 0, rgb(0x222831));
            }
            for y in [2, 3] {
                put(2, y, rgb(0xf0883e));
                put(9, y, rgb(0xf0883e));
            }
        }
        Look::Reviewer => {
            for (x, y) in [(10, 6), (11, 6), (10, 7), (11, 7)] {
                put(x, y + f, rgb(0x9ecbff));
            }
            put(10, 8 + f, rgb(0x8b949e));
        }
        Look::Auditor => {
            for x in [3, 4, 7, 8] {
                put(x, 3, rgb(0x0b0e14));
            }
            put(5, 6, rgb(0x111111));
            put(6, 6, rgb(0x111111));
            for (x, y) in [(10, 7), (11, 7), (10, 8), (11, 8)] {
                put(x, y, rgb(0xf0f6fc));
            }
            put(10, 6, rgb(0x8b949e));
            put(11, 6, rgb(0x8b949e));
        }
    }

    match mood {
        Mood::Working => {}
        Mood::Review => {
            put(9 + f, 1, rgb(0xd29922));
            put(10 + f, 1, rgb(0xd29922));
        }
        Mood::Blocked => {
            let c = rgb(if f == 1 { 0xff7b72 } else { 0xf85149 });
            for y in [0, 1, 3] {
                put(0, y, c);
            }
            put(11, 1, skin);
            for y in 2..=4 {
                put(11, y, shirt_color);
            }
        }
        Mood::Done => {
            for (x, y) in [(9, 1), (10, 2), (11, 1), (11, 0)] {
                put(x, y, rgb(0x3fb950));
            }
            put(10, 8, rgb(0xf0b840));
            put(11, 8, rgb(0xc0392b));
        }
        Mood::Idle => {
            put(9 + f, 1 - f, rgb(0x8b949e));
            put(10 + f, f, rgb(0x8b949e));
            for (x, y) in [(0, 0), (1, 0), (0, 1)] {
                put(x, y, rgb(0x6e7681));
            }
            put(6, 5, rgb(0x79c0ff));
        }
        Mood::Failed => {
            put(11, 8, rgb(0xf85149));
            put(10, 8, rgb(0xf85149));
            put(11, 7, rgb(if f == 1 { 0xf0883e } else { 0xf85149 }));
            put(11, 6, rgb(if f == 1 { 0xf0b840 } else { 0xf0883e }));
            if f == 1 {
                put(10, 7, rgb(0xf0883e));
            }
            put(10, 3, rgb(0x79c0ff));
            put(1, 0, hair);
            put(10, 0, hair);
        }
        Mood::Paused => {
            put(9, 8, rgb(0xf0f6fc));
            put(10, 8, rgb(0xf0f6fc));
            if f == 1 {
                put(10, 7, rgb(0x6e7681));
            }
            put(11, 0, rgb(0x8b949e));
        }
    }
    g
}

/// A few office one-liners per mood. Fixed text: no network, no model.
pub(super) fn quips(mood: Mood) -> &'static [&'static str] {
    match mood {
        Mood::Working => &[
            "works on my machine",
            "one more thing...",
            "grep first, ask later",
            "just 5 more minutes",
        ],
        Mood::Review => &[
            "LGTM... almost",
            "nit: trailing space",
            "left a few comments",
            "can we bikeshed this?",
        ],
        Mood::Blocked => &[
            "*raises hand* may I?",
            "waiting for sign-off",
            "quick question...",
        ],
        Mood::Done => &[
            "merged, going home",
            "shipped. pizza time",
            "approved. high five",
        ],
        Mood::Idle => &[
            "zzz... standup at 10",
            "any tickets for me?",
            "waiting in queue",
        ],
        Mood::Failed => &[
            "this is fine.",
            "rollback! rollback!",
            "it passed yesterday",
        ],
        Mood::Paused => &["coffee break, brb", "back in 5", "out for lunch"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOKS: [Look; 5] = [
        Look::Orchestrator,
        Look::Planner,
        Look::Worker,
        Look::Reviewer,
        Look::Auditor,
    ];
    const MOODS: [Mood; 7] = [
        Mood::Working,
        Mood::Review,
        Mood::Blocked,
        Mood::Done,
        Mood::Idle,
        Mood::Failed,
        Mood::Paused,
    ];

    fn persona(look: Look, mood: Mood) -> Persona {
        Persona {
            look,
            mood,
            round: 2,
            notes: 2,
            tired: false,
            seed: 7,
        }
    }

    fn filled(sprite: &Sprite) -> usize {
        sprite.iter().flatten().filter(|px| px.is_some()).count()
    }

    #[test]
    fn base_rows_are_the_sprite_width() {
        assert!(BASE.iter().all(|row| row.len() == SPRITE_W));
    }

    #[test]
    fn every_look_and_mood_draws_something_distinct() {
        let mut seen = std::collections::HashSet::new();
        for look in LOOKS {
            for mood in MOODS {
                let sprite = sprite(&persona(look, mood), 0);
                assert!(filled(&sprite) > 60, "{look:?} {mood:?}");
                assert!(seen.insert(sprite), "{look:?} {mood:?} repeats another");
            }
        }
    }

    #[test]
    fn working_animates() {
        let p = persona(Look::Worker, Mood::Working);
        assert_ne!(sprite(&p, 0), sprite(&p, 1));
        assert_eq!(sprite(&p, 0), sprite(&p, 2), "the frame is its parity");
    }

    #[test]
    fn rounds_notes_and_tiredness_show() {
        let mut p = persona(Look::Worker, Mood::Working);
        let plain = sprite(&p, 0);
        p.round = 3;
        assert_ne!(sprite(&p, 0), plain);
        p.round = 2;
        p.notes = 0;
        assert_ne!(sprite(&p, 0), plain);
        p.notes = 2;
        p.tired = true;
        assert_ne!(sprite(&p, 0), plain);
    }

    #[test]
    fn seed_changes_hair_or_skin_but_not_the_shape() {
        let mut a = persona(Look::Worker, Mood::Working);
        let mut b = a;
        b.seed = 1;
        a.seed = 2;
        let (sa, sb) = (sprite(&a, 0), sprite(&b, 0));
        assert_ne!(sa, sb);
        assert_eq!(filled(&sa), filled(&sb));
    }

    #[test]
    fn quips_fit_two_short_rows() {
        for mood in MOODS {
            assert!(!quips(mood).is_empty());
            for quip in quips(mood) {
                assert!(quip.chars().count() <= 24, "{quip}");
                assert!(quip.is_ascii(), "{quip}");
            }
        }
    }
}
