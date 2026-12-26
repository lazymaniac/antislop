//! The office building in cells: floors with equal places for rooms, the
//! lift between them, a roof above and the street below. The layout puts the
//! work units into the rooms; places nobody needs become shared rooms.

use super::super::Node;

/// Rows of a room: ten of picture, then two of text.
pub(in crate::lean::tui::graph) const ROOM_HEIGHT: u16 = 12;
/// Rows of a floor where nothing goes on: a row of windows and one of text.
pub(in crate::lean::tui::graph) const CLOSED_HEIGHT: u16 = 4;
/// Rows of text below the picture of a room.
pub(in crate::lean::tui::graph) const STRIP: u16 = 2;
/// Columns of the lift shaft between two rooms.
pub(in crate::lean::tui::graph) const SHAFT: u16 = 10;
/// Columns of an outer wall.
pub(in crate::lean::tui::graph) const WALL: u16 = 2;
pub(in crate::lean::tui::graph) const MIN_ROOM: u16 = 50;
pub(in crate::lean::tui::graph) const MAX_ROOM: u16 = 60;
/// Rows of slab between two floors.
const SLAB: u16 = 3;
/// Rows of the rooms on the ground floor, which belong to nobody.
const LOBBY: u16 = 10;

/// Where everything of the building stands, in cells of the graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::lean::tui::graph) struct Building {
    /// The first column of the first room.
    pub(in crate::lean::tui::graph) x: u16,
    pub(in crate::lean::tui::graph) room: u16,
    pub(in crate::lean::tui::graph) slots: u16,
    /// The top row of the uppermost floor.
    pub(in crate::lean::tui::graph) roof: u16,
    /// The first row of the street.
    pub(in crate::lean::tui::graph) street: u16,
    pub(in crate::lean::tui::graph) floors: Vec<Floor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui::graph) struct Floor {
    pub(in crate::lean::tui::graph) y: u16,
    pub(in crate::lean::tui::graph) height: u16,
    /// The places no agent has.
    pub(in crate::lean::tui::graph) vacant: Vec<u16>,
    /// Text stands below its rooms.
    pub(in crate::lean::tui::graph) captioned: bool,
}

impl Floor {
    /// Rows of text below the rooms of this floor.
    pub(in crate::lean::tui::graph) fn strip(&self) -> u16 {
        if self.captioned {
            strip(self.height)
        } else {
            0
        }
    }

    /// Whether only its windows are seen.
    pub(in crate::lean::tui::graph) fn is_closed(&self) -> bool {
        is_closed(self.height)
    }
}

/// Whether a floor `height` rows high is too low to look into its rooms.
pub(in crate::lean::tui::graph) fn is_closed(height: u16) -> bool {
    height <= CLOSED_HEIGHT
}

/// Rows of text below the picture of a room `height` rows high.
pub(in crate::lean::tui::graph) fn strip(height: u16) -> u16 {
    if is_closed(height) { 1 } else { STRIP }
}

/// How many rooms stand side by side in `width` columns with `reserve` kept
/// clear on either side, and how wide they are. Two narrower rooms are better
/// than a single wide one; a third has to fit at full width.
pub(in crate::lean::tui::graph) fn rooms_across(width: u16, reserve: u16) -> (u16, u16) {
    let space = width.saturating_sub(2 * reserve.max(WALL)) + SHAFT;
    let wide = space / (MAX_ROOM + SHAFT);
    let narrow = space / (MIN_ROOM + SHAFT);
    let across = wide.max(narrow.min(2)).max(1);
    let room = (space / across).saturating_sub(SHAFT);
    (across, room.clamp(MIN_ROOM, MAX_ROOM))
}

/// Rows above the uppermost floor: for the sky and the sign when there is
/// room for them.
pub(in crate::lean::tui::graph) fn roof_rows(height: Option<u16>) -> u16 {
    match height {
        Some(34..) | None => 14,
        Some(24..) => 7,
        Some(_) => 1,
    }
}

/// Rows below the lowest floor: slab, lobby and street.
fn ground_rows(height: Option<u16>) -> (u16, u16, u16) {
    match height {
        Some(34..) | None => (SLAB, LOBBY, 7),
        Some(24..) => (1, 0, 6),
        Some(_) => (1, 0, 0),
    }
}

impl Building {
    /// Columns from the first room to the last.
    pub(in crate::lean::tui::graph) fn width(&self) -> u16 {
        (self.slots * (self.room + SHAFT)).saturating_sub(SHAFT)
    }

    pub(in crate::lean::tui::graph) fn column(&self, slot: u16) -> u16 {
        self.x + slot * (self.room + SHAFT)
    }

    /// Rows below a lowest floor that ends in the viewport `height` rows
    /// high, and what is left of them for more sky.
    pub(in crate::lean::tui::graph) fn rows_below(height: Option<u16>) -> u16 {
        let (slab, lobby, street) = ground_rows(height);
        slab + lobby + street
    }

    /// Learns from the placed cards which floors there are and which places
    /// on them are free. `bottom` is the row below the lowest floor.
    pub(in crate::lean::tui::graph) fn furnish(
        &mut self,
        nodes: &[Node],
        bottom: u16,
        height: Option<u16>,
    ) {
        let mut floors = std::collections::BTreeMap::<u16, Floor>::new();
        for node in nodes.iter().filter(|node| node.visible) {
            let floor = floors.entry(node.y).or_insert_with(|| Floor {
                y: node.y,
                height: 0,
                vacant: (0..self.slots).collect(),
                captioned: true,
            });
            floor.height = floor.height.max(node.height);
            floor.vacant.retain(|&slot| {
                let x = self.column(slot);
                node.right() <= x || x + self.room <= node.x
            });
        }
        self.floors = floors.into_values().collect();
        let (slab, lobby, _) = ground_rows(height);
        if lobby > 0 {
            self.floors.push(Floor {
                y: bottom + slab,
                height: lobby,
                vacant: (0..self.slots).collect(),
                captioned: false,
            });
        }
        self.street = bottom + slab + lobby;
    }
}

/// Which place each unit of a row gets. `wanted` is where its parents are;
/// the order of the row stays, and whoever has no wish goes to `side`.
pub(in crate::lean::tui::graph) fn assign_slots(
    wanted: &[Option<f64>],
    slots: usize,
    side: usize,
) -> Vec<usize> {
    let count = wanted.len();
    let mut next = 0;
    wanted
        .iter()
        .enumerate()
        .map(|(index, wish)| {
            let last = slots.saturating_sub(count - index).max(next);
            let slot = match wish {
                // Between two places the side decides.
                Some(at) if (at.fract() - 0.5).abs() < 0.01 => at.floor() as usize + side % 2,
                Some(at) => at.round() as usize,
                None => side % slots.max(1),
            };
            let slot = slot.clamp(next, last);
            next = slot + 1;
            slot
        })
        .collect()
}
