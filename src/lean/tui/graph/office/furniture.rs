//! What every workstation has: a chair, a monitor and the owner's things.

use super::people::{Job, Pose, mug};
use super::pixmap::{Pixmap, Rgb};

const QUADRANT_MARK: i32 = 2;

/// The desk line of a workstation, in pixels from the sprite's top.
pub(super) const DESK: i32 = 28;

/// The chair's back, seen beside the neck or alone when nobody sits there.
pub(super) fn chair(picture: &mut Pixmap, empty: bool) {
    let (x, y, w) = if empty { (17, 12, 18) } else { (14, 14, 24) };
    picture.rect((x + 1, y), (w - 2, 2), 0x4e5766);
    picture.rect((x, y + 2), (w, DESK - y - 2), 0x383f4c);
    picture.rect((x + w - 2, y + 2), (2, DESK - y - 2), 0x2b313c);
    if empty {
        picture.rect((x + 3, y + 4), (w - 6, 8), 0x434b59);
    }
}

/// The back of the monitor; its lamp shows the agent's state.
pub(super) fn monitor(picture: &mut Pixmap, lamp: Rgb, on: bool) {
    let shell = if on { 0x525b69 } else { 0x363c47 };
    let rim = if on { 0x677182 } else { 0x454c59 };
    let back = if on { 0x3e4552 } else { 0x2a2f38 };
    picture.rect((38, 16), (14, 10), shell);
    picture.rect((38, 16), (12, 2), rim);
    picture.rect((40, 18), (10, 6), back);
    picture.rect((44, 20), (2, 2), lamp);
    picture.rect((44, 26), (3, 2), 0x2a2f38);
    picture.rect((40, 27), (10, 1), 0x2a2f38);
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
        let color = [0xd4d9dc, 0x7caac4, 0xc7847a][index as usize];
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
            for (x, color) in [(8, 0x3d9968), (12, 0x467eb3)] {
                picture.rect((x, base - 6), (3, 6), color);
                picture.rect((x, base - 6), (3, 2), 0xb0b8c2);
                picture.rect((x + 2, base - 4), (1, 4), 0x232933);
            }
        }
        _ => {
            picture.blocks(
                (6, base),
                &[
                    (2, -10, 6, 4, 0x5c8544),
                    (0, -8, 4, 2, 0x7ca352),
                    (6, -8, 4, 2, 0x496b36),
                    (4, -6, 2, 2, 0x496b36),
                    (2, -4, 6, 4, 0xa8583e),
                    (6, -4, 2, 4, 0x7d3f2c),
                ],
            );
        }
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
            for (x, y) in (44..46).flat_map(|x| (12..16).map(move |y| (x, y))) {
                if picture.get(x, y).is_none() {
                    picture.set(x as i32, y as i32, 0x677182);
                }
            }
            picture.rect((38, 2), (14, 10), 0x677182);
            picture.rect((40, 4), (10, 6), 0x0c1418);
            for at in [(40, 4), (42, 6), (40, 8)] {
                picture.rect(at, (QUADRANT_MARK, QUADRANT_MARK), 0x7ee0a3);
            }
            let progress = (1 + step.min(2) as i32) * QUADRANT_MARK;
            picture.rect((44, 8), (progress, QUADRANT_MARK), 0x7ee0a3);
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
            let rise = (step / 2) as i32 * 2;
            let ink = 0xa9bcc4;
            let art = [
                "zzzzzz", "zzzzzz", "...zz.", "...zz.", ".zz...", ".zz...", "zzzzzz", "zzzzzz",
            ];
            for at in [(36, 8 - rise), (44, 2 - rise)] {
                picture.stamp(at, &art, |letter| (letter == b'z').then_some(ink));
            }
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
