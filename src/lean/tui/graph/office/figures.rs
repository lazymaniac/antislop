//! People and animals far behind the desks: silhouettes without a face, a
//! bright color or a word. Only their movement tells what they are up to.

use super::colors::{EDGE, GLOW, HIGH, MID, WOOD};
use super::stage::{Block, Stage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Stand,
    Carry,
    Talk,
    Laugh,
    Yell,
    Cower,
    Paddle,
    Kick,
    Throw,
    Cheer,
    Point,
    Mop,
    Phone,
    Sit,
    /// On the couch, and something is very funny.
    Giggle,
}

/// Width of a person, in pixels; their feet stand on `y`.
const PERSON: i32 = 7;

fn turned(blocks: &mut [Block], width: i32) {
    for block in blocks {
        block.0 = width - block.0 - block.2;
    }
}

/// Somebody 18 pixels tall, looking right unless `left`.
pub(super) fn person(stage: &mut Stage, at: (i32, i32), left: bool, act: Act, step: u64) {
    let beat = (step % 2) as i32;
    let bob = match act {
        Act::Laugh | Act::Yell | Act::Giggle | Act::Carry => beat,
        Act::Cheer => -3 * beat,
        Act::Cower => 2,
        _ => 0,
    };
    let lean = i32::from(matches!(act, Act::Laugh | Act::Giggle)) * -beat;
    let mut body = vec![
        (1 + lean, bob - 18, 5, 5, EDGE),
        (0, bob - 13, PERSON, 7, HIGH),
    ];
    body.extend(legs(act, step));
    let shoulder = bob - 12;
    match act {
        Act::Stand | Act::Sit => body.push((6, shoulder, 2, 5, HIGH)),
        Act::Carry => body.extend([
            (6, shoulder, 9, 8, WOOD),
            (6, shoulder, 9, 1, MID),
            (5, shoulder + 3, 3, 2, HIGH),
        ]),
        Act::Talk => {
            let lift = [0, 2, 4, 2][(step % 4) as usize];
            body.extend([(6, shoulder, 3, 2, HIGH), (8, shoulder - lift, 3, 2, EDGE)]);
        }
        Act::Laugh | Act::Giggle => body.extend([
            (3, shoulder + 3, 5, 2, EDGE),
            (-1, shoulder + 1 - beat, 2, 4, HIGH),
        ]),
        Act::Yell => body.extend([
            (6, shoulder - beat, 6, 2, HIGH),
            (12, shoulder - beat, 2, 2, EDGE),
        ]),
        Act::Cower => body.extend([
            (-1, shoulder - 6 - beat, 2, 8, HIGH),
            (6, shoulder - 6 - beat, 2, 8, HIGH),
        ]),
        Act::Paddle => {
            let up = if beat == 1 { 5 } else { 0 };
            body.extend([(6, shoulder, 4, 2, HIGH), (9, shoulder - up, 3, 4, EDGE)]);
        }
        Act::Kick => body.extend([
            (-2, shoulder - 4 * beat, 3, 4, HIGH),
            (6, shoulder - 4 * beat, 3, 4, HIGH),
        ]),
        Act::Throw if beat == 1 => body.push((5, shoulder - 8, 2, 9, HIGH)),
        Act::Throw => body.push((6, shoulder, 6, 2, HIGH)),
        Act::Cheer => body.extend([
            (-1, shoulder - 8, 2, 9, HIGH),
            (6, shoulder - 8, 2, 9, HIGH),
        ]),
        Act::Point => body.extend([
            (6, shoulder - 1, 5, 2, HIGH),
            (11, shoulder - 7 - beat, 1, 8, EDGE),
        ]),
        Act::Mop => {
            let reach = [6, 9, 12, 9][(step % 4) as usize];
            body.extend([
                (6, shoulder, 4, 2, HIGH),
                (reach, -14, 1, 13, EDGE),
                (reach - 2, -1, 6, 1, EDGE),
            ]);
        }
        Act::Phone => body.extend([(6, shoulder + 1, 3, 2, HIGH), (8, shoulder - 2, 2, 4, GLOW)]),
    }
    if left {
        turned(&mut body, PERSON);
    }
    stage.behind(at, &body);
}

fn legs(act: Act, step: u64) -> [Block; 2] {
    match act {
        Act::Carry => {
            let (near, far) = [(-1, 2), (1, 0), (2, -1), (1, 0)][(step % 4) as usize];
            [(1 + near, -6, 2, 6, MID), (3 + far, -6, 2, 6, MID)]
        }
        Act::Kick if step.is_multiple_of(2) => [(1, -6, 2, 6, MID), (4, -6, 8, 2, MID)],
        Act::Sit | Act::Giggle => [(4, -6, 6, 2, MID), (8, -5, 2, 5, MID)],
        Act::Cheer => {
            let air = 3 * (step % 2) as i32;
            [(1, -6 - air, 2, 6, MID), (4, -6 - air, 2, 6, MID)]
        }
        _ => [(1, -6, 2, 6, MID), (4, -6, 2, 6, MID)],
    }
}

/// A dog 13 pixels long, running or, with `step` standing still, waiting.
pub(super) fn dog(stage: &mut Stage, at: (i32, i32), left: bool, step: u64) {
    let beat = (step % 2) as i32;
    let mut body = [
        (0, -8, 9, 4, HIGH),
        (8, -10, 5, 4, EDGE),
        (8, -8, 2, 4, MID),
        (beat, -4, 2, 4, HIGH),
        (3 - beat, -4, 2, 4, MID),
        (6 + beat, -4, 2, 4, HIGH),
        (8 - beat, -4, 2, 4, MID),
        (-2, -10 + beat * 2, 2, 2, EDGE),
    ];
    if left {
        turned(&mut body, 13);
    }
    stage.behind(at, &body);
}

/// A cat 13 pixels long on its way, not in a hurry.
pub(super) fn cat(stage: &mut Stage, at: (i32, i32), left: bool, step: u64) {
    let beat = (step % 2) as i32;
    let mut body = [
        (1, -6, 8, 4, HIGH),
        (8, -8, 4, 4, EDGE),
        (8, -10, 2, 2, EDGE),
        (11, -10, 2, 2, EDGE),
        (1 + beat, -3, 2, 3, HIGH),
        (3 - beat, -3, 2, 3, MID),
        (6 + beat, -3, 2, 3, HIGH),
        (8 - beat, -3, 2, 3, MID),
        (0, -10, 2, 4, EDGE),
        (beat - 1, -12, 2, 2, EDGE),
    ];
    if left {
        turned(&mut body, 13);
    }
    stage.behind(at, &body);
}

/// A cat that sits and watches; `paw` stretches towards something.
pub(super) fn sitting_cat(stage: &mut Stage, at: (i32, i32), paw: bool, step: u64) {
    let tail = (step % 2) as i32;
    stage.behind(
        at,
        &[
            (1, -6, 5, 6, HIGH),
            (0, -10, 6, 4, EDGE),
            (0, -12, 2, 2, EDGE),
            (4, -12, 2, 2, EDGE),
            (6, -2 - tail, 3, 2, HIGH),
            (
                if paw { -3 } else { 1 },
                -4,
                if paw { 4 } else { 2 },
                2,
                EDGE,
            ),
        ],
    );
}

/// The robot vacuum, with the cat that took it over.
pub(super) fn vacuum(stage: &mut Stage, (x, y): (i32, i32), step: u64) {
    stage.behind((x, y), &[(0, -2, 13, 2, MID), (1, -3, 11, 1, HIGH)]);
    sitting_cat(stage, (x + 3, y - 3), false, step);
}
