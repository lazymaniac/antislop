//! What every workstation has: a chair, a monitor and the owner's things.

use super::people::{Job, Pose, mug};
use super::pixmap::{Pixmap, Rgb};

/// The desk line of a workstation, in pixels from the sprite's top.
pub(super) const DESK: i32 = 28;

/// The chair's back, seen beside the neck or alone when nobody sits there.
pub(super) fn chair(picture: &mut Pixmap, empty: bool) {
    let (x, y, w) = if empty { (17, 12, 18) } else { (14, 14, 24) };
    picture.rect((x + 1, y), (w - 2, 1), 0x4a5160);
    picture.rect((x, y + 1), (w, DESK - y), 0x3b414e);
    if empty {
        picture.rect((x + 3, y + 3), (w - 6, 8), 0x444b59);
    }
}

/// The back of the monitor; its lamp shows the agent's state.
pub(super) fn monitor(picture: &mut Pixmap, lamp: Rgb, on: bool) {
    picture.rect((38, 16), (14, 9), if on { 0x59616f } else { 0x3a404b });
    picture.rect((39, 17), (12, 7), if on { 0x454c59 } else { 0x2f343e });
    picture.rect((44, 20), (2, 2), lamp);
    picture.rect((44, 25), (3, 2), 0x2f343e);
    picture.rect((41, 27), (9, 1), 0x2f343e);
}

/// Sticky notes on the monitor, one per open comment.
pub(super) fn notes(picture: &mut Pixmap, count: usize) {
    for (index, color) in [0xf7d154, 0xff8fb1, 0x7ee0a3]
        .into_iter()
        .enumerate()
        .take(count)
    {
        picture.rect((38 + index as i32 * 5, 12), (4, 4), color);
    }
}

/// One used mug per round, stacked at the desk's left edge.
pub(super) fn mugs(picture: &mut Pixmap, rounds: u64) {
    for index in 0..rounds.min(3) as i32 {
        let color = [0xf0f3f7, 0x8fc7e8, 0xe89b8f][index as usize];
        mug(picture, (2, DESK - 5 - index * 4), color);
    }
}

/// The thing that gives the desk's owner away.
pub(super) fn keepsake(picture: &mut Pixmap, job: Job, seed: u64) {
    let base = DESK;
    let ink = |colors: &'static [(u8, Rgb)]| {
        move |letter: u8| {
            colors
                .iter()
                .find(|(key, _)| *key == letter)
                .map(|(_, color)| *color)
        }
    };
    match job {
        // The award nobody else voted for.
        Job::Manager => picture.stamp(
            (8, base - 8),
            &[
                "gygyg", "gyyyg", ".yyy.", "..y..", "..y..", ".kkk.", "kkkkk", "kkkkk",
            ],
            ink(&[(b'g', 0xc9962a), (b'y', 0xf8d35a), (b'k', 0x3a2a1c)]),
        ),
        // Somebody put a stapler in jelly again.
        Job::Assistant => picture.stamp(
            (7, base - 6),
            &[
                ".jjjjj.", "jjjjjjj", "jrrrrjj", "jjjrrrj", "jkkkkkj", "jjjjjjj",
            ],
            ink(&[(b'j', 0xf2d34a), (b'r', 0xb03a2e), (b'k', 0x4a3a1c)]),
        ),
        Job::ProjectManager | Job::Architect => picture.stamp(
            (8, base - 8),
            &[
                "..bb.", ".bbbw", ".bwbw", "bbwb.", "bbbw.", "gggg.", "gggg.", "gggg.",
            ],
            ink(&[(b'b', 0x4f8fd0), (b'w', 0xe8f2fb), (b'g', 0x6b7280)]),
        ),
        Job::Security => picture.stamp(
            (8, base - 5),
            &[".ppppp", "pp.ppp", "pppppp", "bbbbbb", ".bbbb."],
            ink(&[(b'p', 0xe79ac0), (b'b', 0xc98a4b)]),
        ),
        Job::Accountant | Job::Auditor => picture.stamp(
            (7, base - 9),
            &[
                "..ww..", "..ww..", "..ww..", "kkkkkk", "kggggk", "kkkkkk", "kwkwrk", "kwkwrk",
                "kkkkkk",
            ],
            ink(&[
                (b'w', 0xf3f1e7),
                (b'k', 0x3a404b),
                (b'g', 0x8fd0a0),
                (b'r', 0xd05a4a),
            ]),
        ),
        Job::Warehouse => picture.stamp(
            (6, base - 8),
            &[
                "bbbttbbb", "bbbttbbb", "bbbttbbb", "bbbbbbbb", "bbbbbbbb", "bkkbbbbb", "bbbbbbbb",
                "bbbbbbbb",
            ],
            ink(&[(b'b', 0xc79a62), (b't', 0xe8d9b0), (b'k', 0x6b4a28)]),
        ),
        Job::Janitor => picture.stamp(
            (8, base - 9),
            &[
                ".kk..", "kbk..", ".b...", "bbbb.", "bwwb.", "bwwb.", "bbbb.", "bbbb.", "bbbb.",
            ],
            ink(&[(b'k', 0xe05a4a), (b'b', 0x4fb3d9), (b'w', 0xf4f6f8)]),
        ),
        // Whoever has no emblem lives on energy drinks, or grows a plant.
        _ if seed.is_multiple_of(2) => {
            for (x, color) in [(8, 0x3fd07a), (12, 0x4aa3f0)] {
                picture.rect((x, base - 7), (3, 7), color);
                picture.rect((x, base - 7), (3, 1), 0xc8ced8);
                picture.rect((x + 1, base - 5), (1, 3), 0x14181f);
            }
        }
        _ => picture.stamp(
            (7, base - 11),
            &[
                "l....l..", ".l..l..l", ".lb.b.l.", "..bb.b..", "l..bb...", "...b....", "...b....",
                ".pppppp.", ".pppppp.", "..pppp..", "..pppp..",
            ],
            ink(&[(b'l', 0xa8853a), (b'b', 0x7a5a30), (b'p', 0xb5573a)]),
        ),
    }
}

/// The small sign beside the head: what the hands alone cannot show.
pub(super) fn emote(picture: &mut Pixmap, pose: Pose, frame: u64) {
    let step = frame % 4;
    match pose {
        Pose::Thinking => {
            for dot in 0..3 {
                let color = if step > dot { 0xe7edeb } else { 0x55646b };
                picture.rect((38 + dot as i32 * 4, 6), (2, 2), color);
            }
        }
        Pose::Watching => {
            picture.rect((37, 2), (15, 10), 0x0c1418);
            picture.rect((37, 2), (15, 1), 0x6b7785);
            picture.set(39, 4, 0x7ee0a3);
            picture.set(40, 5, 0x7ee0a3);
            picture.set(39, 6, 0x7ee0a3);
            if step.is_multiple_of(2) {
                picture.rect((42, 6), (3, 1), 0x7ee0a3);
            }
            picture.rect((39, 9), (11, 1), 0x33424a);
            picture.rect((39, 9), (2 + (frame % 10) as i32, 1), 0x7ee0a3);
        }
        Pose::Browsing => picture.stamp(
            (40, 3),
            &[
                "..bbbb..", ".bgbbgb.", "bggbbggb", "bgggbbgb", "bbggbbbb", "bbgbbggb", ".bbbbgb.",
                "..bbbb..",
            ],
            |letter| match letter {
                b'b' => Some(0x4aa3f0),
                b'g' => Some(0x62c87a),
                _ => None,
            },
        ),
        Pose::HandUp => {
            let color = if step.is_multiple_of(2) {
                0xffb454
            } else {
                0xffd79a
            };
            picture.rect((43, 1), (3, 7), color);
            picture.rect((43, 9), (3, 3), color);
        }
        Pose::Sleeping => {
            let z = ["zzzz", "..z.", ".z..", "zzzz"];
            let ink = |letter| (letter == b'z').then_some(0x9fb2ba);
            picture.stamp((37, 9 - (step / 2) as i32), &z, ink);
            picture.stamp((44, 4 - (step / 2) as i32), &z, ink);
        }
        Pose::Panicking => {
            // The monitor is on fire. This is fine.
            for (index, height) in [4, 7, 5, 9, 6, 8, 4].into_iter().enumerate() {
                let height = height + ((frame as usize + index) % 3) as i32;
                let x = 38 + index as i32 * 2;
                picture.rect((x, 16 - height), (2, height), 0xe8532e);
                picture.rect((x, 16 - height / 2), (2, height / 2), 0xffc24a);
            }
        }
        _ => {}
    }
}
