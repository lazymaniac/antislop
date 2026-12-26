//! The colors that carry a meaning: how the work stands, what is chosen and
//! what depends on what. The colors of things live where the things are drawn.

use super::pixmap::Rgb;
use super::rooms::State;

/// The night outside and between the rooms.
pub(super) const NIGHT: Rgb = 0x10162c;
pub(super) const PAPER: Rgb = 0xf4f0e6;
/// The frame around the room in focus.
pub(super) const FOCUS: Rgb = 0xffe28a;

/// The strip below a room and what is written on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Strip {
    pub(super) paper: Rgb,
    pub(super) title: Rgb,
    pub(super) dim: Rgb,
    /// The state, in words.
    pub(super) state: Rgb,
    /// Ink and paper of the name plate.
    pub(super) plate: (Rgb, Rgb),
}

/// The signal color of a state.
pub(super) fn signal(state: State) -> Rgb {
    match state {
        State::Working => 0x7ff0c8,
        State::Reviewing => 0x9ac0ff,
        State::Asking => 0xffd060,
        State::Failed => 0xff8a78,
        State::Waiting | State::Shared => 0x9aa4c8,
        State::Done => 0x78c890,
        State::Planned => 0x7fb0e0,
    }
}

pub(super) fn strip(state: State, selected: bool) -> Strip {
    let signal = signal(state);
    let live = state.is_live() || state == State::Failed;
    let paper = match state {
        _ if selected => 0x2c3560,
        State::Done => 0x161b30,
        State::Waiting | State::Planned | State::Shared => 0x181d36,
        State::Asking => 0x2e2a3a,
        State::Failed => 0x33203a,
        State::Working | State::Reviewing => 0x1f2646,
    };
    Strip {
        paper,
        title: if live || selected { 0xffffff } else { 0xb0b8d4 },
        dim: if selected { 0xb8c4e8 } else { 0x9aa4c8 },
        state: if live { signal } else { 0xa4aed0 },
        plate: if live {
            (NIGHT, signal)
        } else {
            (0xc8d0e8, 0x2c3456)
        },
    }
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
    glass: 0x5a6694,
    parcel: 0xd8fff0,
    shell: 0x3f9a8a,
};
pub(super) const USED_TUBE: Tube = Tube {
    glass: 0x3f7a80,
    ..EMPTY_TUBE
};
pub(super) const BUSY_TUBE: Tube = Tube {
    glass: 0x58b0a4,
    ..EMPTY_TUBE
};
pub(super) const FOCUS_TUBE: Tube = Tube {
    glass: 0xffd87a,
    parcel: 0xfff4d0,
    shell: 0xffb040,
};
pub(super) const REVIEW_TUBE: Tube = Tube {
    glass: 0x6a86c8,
    parcel: 0xe0ecff,
    shell: 0x4c6ab8,
};
pub(super) const MAIL_TUBE: Tube = Tube {
    glass: 0x9a7ad8,
    parcel: 0xf4e8ff,
    shell: 0x7a5ac0,
};
pub(super) const CHARGE_TUBE: Tube = Tube {
    glass: 0x5a6078,
    parcel: 0xd0d6e8,
    shell: 0x4a5068,
};

pub(super) fn bubble_paper(state: State) -> Rgb {
    match state {
        State::Failed => 0xffe0d8,
        State::Asking => 0xfff0c0,
        _ => PAPER,
    }
}
