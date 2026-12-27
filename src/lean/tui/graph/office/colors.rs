//! The colors that carry a meaning: how the work stands, what is chosen, what
//! depends on what and what the user should look at first. The colors of
//! things live where the things are drawn.

use super::brief::Attention;
use super::pixmap::Rgb;

/// The night outside and between the rooms.
pub(super) const NIGHT: Rgb = 0x10162c;
pub(super) const PAPER: Rgb = 0xf4f0e6;
/// The frame around the room in focus. It is no color of a state: gold and
/// red are for what needs the user.
pub(super) const FOCUS: Rgb = 0xf4f7ff;

/// Lines that came and lines that went, on the sign of a room.
pub(super) const ADDED: Rgb = 0x86f0a8;
pub(super) const REMOVED: Rgb = 0xff9c8c;

/// What is out of the ordinary, but asks nothing of the user.
pub(super) const UNUSUAL: Rgb = 0xffd28a;

/// The front of a room's floor and what is written on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Front {
    pub(super) paper: Rgb,
    pub(super) title: Rgb,
    pub(super) dim: Rgb,
    /// The state, as a sign and in words.
    pub(super) state: Rgb,
    /// How dark the joints of the floor are.
    pub(super) joints: f32,
}

/// The color that says what somebody asks of the user.
pub(super) fn signal(attention: Attention) -> Rgb {
    match attention {
        Attention::NeedsUser => 0xffd060,
        Attention::Failed | Attention::Blocked => 0xff8a78,
        Attention::Working => 0x7ff0c8,
        Attention::Reviewing => 0x9ac0ff,
        Attention::Waiting => 0x9aa4c8,
        Attention::Done => 0x78c890,
    }
}

/// `color` in the brightness that has `most` as its strongest part.
fn toned(color: Rgb, most: u32) -> Rgb {
    let part = |shift: u32| (color >> shift) & 0xff;
    let strongest = part(16).max(part(8)).max(part(0)).max(1);
    [16, 8, 0].into_iter().fold(0, |toned, shift| {
        toned | (part(shift) * most / strongest) << shift
    })
}

/// The front of a floor made of `floor`. Where the user is needed it is a lit
/// sign, the only filled one in the building; where nothing happens it is
/// hardly more than the material.
pub(super) fn front(attention: Attention, quiet: bool, floor: Rgb) -> Front {
    if attention.calls() {
        return Front {
            paper: signal(attention),
            title: NIGHT,
            dim: NIGHT,
            state: NIGHT,
            // They would run through the words of a lit sign.
            joints: 0.0,
        };
    }
    if quiet {
        return Front {
            paper: toned(floor, 0x26),
            title: 0x98a0c0,
            dim: 0x8a93b6,
            state: 0x8a93b6,
            joints: 0.35,
        };
    }
    Front {
        paper: toned(floor, 0x40),
        title: 0xffffff,
        dim: 0xb8c4e8,
        state: signal(attention),
        joints: 0.35,
    }
}

/// The edge of a floor, which catches the light of its room.
pub(super) fn edge(front: Front, quiet: bool) -> Rgb {
    super::art::lit(front.paper, if quiet { 0.12 } else { 0.35 })
}

/// A tube between two rooms and the parcels in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Tube {
    pub(super) glass: Rgb,
    pub(super) parcel: Rgb,
    pub(super) shell: Rgb,
}

/// Nothing goes through before the first task is done.
pub(super) const EMPTY_TUBE: Tube = Tube {
    glass: 0x3a4266,
    parcel: 0x9fd8c8,
    shell: 0x2f6e66,
};
pub(super) const USED_TUBE: Tube = Tube {
    glass: 0x263a4a,
    parcel: 0x7fb4a8,
    shell: 0x23504c,
};
pub(super) const BUSY_TUBE: Tube = Tube {
    glass: 0x33625f,
    ..EMPTY_TUBE
};
pub(super) const FOCUS_TUBE: Tube = Tube {
    glass: 0xb4c6ff,
    parcel: 0xffffff,
    shell: 0x7a9cf0,
};
pub(super) const REVIEW_TUBE: Tube = Tube {
    glass: 0x4a5e94,
    parcel: 0xe0ecff,
    shell: 0x4c6ab8,
};
pub(super) const MAIL_TUBE: Tube = Tube {
    glass: 0x9a7ad8,
    parcel: 0xf4e8ff,
    shell: 0x7a5ac0,
};
pub(super) const CHARGE_TUBE: Tube = Tube {
    glass: 0x3e4460,
    parcel: 0xd0d6e8,
    shell: 0x4a5068,
};

/// Paper and ink of what somebody says. Only who needs the user or is in
/// focus speaks up; the others mumble.
pub(super) fn bubble(attention: Attention, selected: bool) -> (Rgb, Rgb) {
    const INK: Rgb = 0x1c2040;
    match attention {
        Attention::Failed => (0xffe0d8, INK),
        Attention::NeedsUser => (0xfff0c0, INK),
        _ if selected => (PAPER, INK),
        _ => (0x2a3256, 0xc4cdf0),
    }
}
