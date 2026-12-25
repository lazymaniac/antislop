//! Every color of the room. The floor, the light and the silhouettes behind
//! the desks use `ROOM` only; the bright ones mean what an agent is up to.

use super::pixmap::Rgb;
use crate::lean::tui::theme::ayu;
use ratatui::style::Color;

const fn rgb(color: Color) -> Rgb {
    match color {
        Color::Rgb(r, g, b) => (r as Rgb) << 16 | (g as Rgb) << 8 | b as Rgb,
        _ => 0,
    }
}

// The app's own colors.
pub(super) const FLOOR: Rgb = rgb(ayu::BG);
pub(super) const TEXT: Rgb = rgb(ayu::FG);
pub(super) const NEEDS_ME: Rgb = rgb(ayu::GOLD);
pub(super) const WORKING: Rgb = rgb(ayu::CYAN);
pub(super) const FAILED: Rgb = rgb(ayu::RED);

// The room: dim, because nothing in it can be acted on.
pub(super) const TILE: Rgb = 0x12191d;
pub(super) const NIGHT: Rgb = 0x0b1013;
pub(super) const WALL: Rgb = 0x141c20;
pub(super) const LOW: Rgb = 0x19232a;
pub(super) const MID: Rgb = 0x223037;
pub(super) const HIGH: Rgb = 0x2f4048;
pub(super) const EDGE: Rgb = 0x3b4f58;
pub(super) const WOOD: Rgb = 0x2c2a27;
pub(super) const LEAF: Rgb = 0x24332b;
pub(super) const GLOW: Rgb = 0x1f3440;
pub(super) const SPARK: Rgb = 0x5b737d;
pub(super) const LAMP: Rgb = 0x57503d;
/// Lines between desks, bright enough to follow across the floor.
pub(super) const CABLE: Rgb = 0x4c6a73;

/// The light around a desk where something happens, from its middle out.
pub(super) const WORK_LIGHT: [Rgb; 3] = [0x222521, 0x1a1f1d, 0x141919];
pub(super) const DECISION_LIGHT: [Rgb; 3] = [0x3b301e, 0x29251b, 0x1b1d19];
pub(super) const TROUBLE_LIGHT: [Rgb; 3] = [0x332025, 0x241c1f, 0x19191b];

pub(super) const BUBBLE_BUSY: (Rgb, Rgb) = (0xc4cfd1, 0x25333b);
pub(super) const BUBBLE_TROUBLE: (Rgb, Rgb) = (0xf0c4c6, 0x3a2228);

/// All a room may consist of besides its desks.
#[cfg(test)]
pub(super) const ROOM: [Rgb; 23] = [
    FLOOR,
    TILE,
    NIGHT,
    WALL,
    LOW,
    MID,
    HIGH,
    EDGE,
    WOOD,
    LEAF,
    GLOW,
    SPARK,
    LAMP,
    CABLE,
    WORK_LIGHT[0],
    WORK_LIGHT[1],
    WORK_LIGHT[2],
    DECISION_LIGHT[0],
    DECISION_LIGHT[1],
    DECISION_LIGHT[2],
    TROUBLE_LIGHT[0],
    TROUBLE_LIGHT[1],
    TROUBLE_LIGHT[2],
];

/// The front of a desk and what is written on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Desk {
    pub(super) top: Rgb,
    pub(super) front: Rgb,
    pub(super) text: Rgb,
    pub(super) dim: Rgb,
    /// The state, in words.
    pub(super) state: Rgb,
    /// Ink and paper of the name plate.
    pub(super) plate: (Rgb, Rgb),
}

pub(super) const NEEDS_ME_DESK: Desk = Desk {
    top: 0xffe0b0,
    front: NEEDS_ME,
    text: FLOOR,
    dim: 0x33291a,
    state: FLOOR,
    plate: (NEEDS_ME, FLOOR),
};
pub(super) const FAILED_DESK: Desk = Desk {
    top: FAILED,
    front: 0x74363b,
    text: TEXT,
    dim: 0xf0c4c6,
    state: 0xffb9bd,
    plate: (FLOOR, FAILED),
};
pub(super) const WORKING_DESK: Desk = Desk {
    top: 0xc68f5d,
    front: 0x5f452f,
    text: TEXT,
    dim: 0xd0c6b8,
    state: WORKING,
    plate: (FLOOR, WORKING),
};
pub(super) const WAITING_DESK: Desk = Desk {
    top: 0x7d6047,
    front: 0x33291f,
    text: 0xb9b4a9,
    dim: 0x9c978c,
    state: 0x9c978c,
    plate: (0xc9c2b4, 0x4a3c2e),
};
pub(super) const DONE_DESK: Desk = Desk {
    top: 0x59483a,
    front: 0x272220,
    text: 0x9a958c,
    dim: 0x908b83,
    state: 0x908b83,
    plate: (0xa39d92, 0x3a312a),
};

pub(super) fn mix(from: Rgb, to: Rgb, percent: u32) -> Rgb {
    let percent = percent.min(100);
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (a, b) = ((from >> shift) & 0xff, (to >> shift) & 0xff);
        out | (((a * (100 - percent) + b * percent) / 100) << shift)
    })
}

/// The color stays, the glare goes: only a live desk may be bright.
pub(super) fn calm(color: Rgb) -> Rgb {
    const BRIGHT: u32 = 130;
    let part = |shift: u32| (color >> shift) & 0xff;
    let top = part(16).max(part(8)).max(part(0));
    if top <= BRIGHT {
        return color;
    }
    let goal = BRIGHT + (top - BRIGHT) / 4;
    [16, 8, 0]
        .into_iter()
        .fold(0, |out, shift| out | ((part(shift) * goal / top) << shift))
}
