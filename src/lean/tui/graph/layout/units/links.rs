use super::*;
use std::collections::{HashMap, HashSet};

/// One bus per visible unit with dependencies. Only keep links another
/// visible path doesn't already imply. Rewrapping never changes the endpoints.
pub(super) fn buses(units: &[Unit]) -> Vec<Bus> {
    let mut buses = Vec::new();
    for (to, unit) in units.iter().enumerate().filter(|(_, unit)| unit.visible) {
        let from: Vec<_> = unit
            .parents
            .iter()
            .copied()
            .filter(|&parent| units[parent].visible && !implied(units, parent, to))
            .collect();
        if !from.is_empty() {
            buses.push(Bus {
                from,
                to,
                lane: None,
            });
        }
    }
    buses
}

pub(super) fn spots(placed: &[Placed]) -> HashMap<usize, &Placed> {
    placed.iter().map(|spot| (spot.unit, spot)).collect()
}

/// A bus fed from rows other than the one right above gets a lane on
/// the side its ends lean to. Recompute these spans when the rows wrap.
pub(super) fn assign_lanes(buses: &mut [Bus], placed: &[Placed]) {
    let spot = spots(placed);
    let mut counts = (0usize, 0usize);
    for bus in buses.iter_mut() {
        let child = spot[&bus.to];
        let mut span = (child.row, child.row);
        let mut offset = 0;
        for parent in bus.from.iter().map(|from| spot[from]) {
            let gap = parent.row + 1;
            if gap != child.row {
                span = (span.0.min(gap), span.1.max(gap));
                offset += parent.offset();
            }
        }
        if span.0 == span.1 {
            bus.lane = None;
            continue;
        }
        let side = match (offset + child.offset()).cmp(&0) {
            std::cmp::Ordering::Less => Side::Left,
            std::cmp::Ordering::Greater => Side::Right,
            std::cmp::Ordering::Equal if counts.0 <= counts.1 => Side::Left,
            std::cmp::Ordering::Equal => Side::Right,
        };
        match side {
            Side::Left => counts.0 += 1,
            Side::Right => counts.1 += 1,
        }
        bus.lane = Some(Lane {
            side,
            index: 0,
            span,
            x: 0,
        });
    }
    pack(buses, Side::Left);
    pack(buses, Side::Right);
}

impl Placed {
    /// Offset from the middle of the row, doubled to stay whole.
    fn offset(&self) -> i32 {
        2 * i32::from(self.x) + i32::from(self.width) - i32::from(self.band.1)
    }
}

/// First-fit columns for one side's lanes, the longest first among those
/// starting together, so nested lanes do not cross.
fn pack(buses: &mut [Bus], side: Side) {
    let mut lanes: Vec<_> = buses
        .iter_mut()
        .filter_map(|bus| bus.lane.as_mut())
        .filter(|lane| lane.side == side)
        .collect();
    lanes.sort_by_key(|lane| (lane.span.0, std::cmp::Reverse(lane.span.1)));
    let mut ends = Vec::new();
    for lane in lanes {
        let (start, end) = lane.span;
        let column = match ends.iter().position(|&last| last < start) {
            Some(free) => {
                ends[free] = end;
                free
            }
            None => {
                ends.push(end);
                ends.len() - 1
            }
        };
        lane.index = column as u16;
    }
}

/// The columns of lanes on each side.
pub(super) fn lane_counts(buses: &[Bus]) -> (u16, u16) {
    buses
        .iter()
        .filter_map(|bus| bus.lane.as_ref())
        .fold((0, 0), |(left, right), lane| match lane.side {
            Side::Left => (left.max(lane.index + 1), right),
            Side::Right => (left, right.max(lane.index + 1)),
        })
}

/// The columns each side keeps clear of the rows the lanes pass: one blank
/// column between neighbouring lanes, the rows and the viewport's edge. The
/// lanes of the office run outside its walls.
pub(super) fn lane_reserve(buses: &[Bus], office: bool) -> u16 {
    let (left, right) = lane_counts(buses);
    let lanes = left.max(right);
    if office {
        office::WALL + LANE_STEP * lanes
    } else if lanes == 0 {
        0
    } else {
        MARGIN.max(1 + LANE_STEP * lanes)
    }
}

/// Whether any lane runs beside `row`.
pub(super) fn crossed(buses: &[Bus], row: usize) -> bool {
    buses
        .iter()
        .filter_map(|bus| bus.lane.as_ref())
        .any(|lane| lane.crosses(row))
}

/// Put the lanes beside the rows they pass, hugging them on either side.
pub(super) fn place_lanes(buses: &mut [Bus], placed: &[Placed], office: bool) {
    let (left_count, right_count) = lane_counts(buses);
    let passed = placed
        .iter()
        .filter(|spot| crossed(buses, spot.row))
        .map(|spot| spot.band);
    let Some((left, right)) = passed.reduce(|(l, r), (x, end)| (l.min(x), r.max(end))) else {
        return;
    };
    let wall = if office { office::WALL } else { 0 };
    let (near_left, near_right) = if office { (1, 1) } else { (2, 1) };
    for lane in buses.iter_mut().filter_map(|bus| bus.lane.as_mut()) {
        lane.x = match lane.side {
            Side::Left => left
                .saturating_sub(wall + near_left)
                .saturating_sub(LANE_STEP * (left_count - 1 - lane.index)),
            Side::Right => right + wall + near_right + LANE_STEP * (right_count - 1 - lane.index),
        };
    }
}

/// Whether `child` reaches `parent` through another visible parent.
fn implied(units: &[Unit], parent: usize, child: usize) -> bool {
    let mut stack: Vec<usize> = units[child]
        .parents
        .iter()
        .copied()
        .filter(|other| *other != parent && units[*other].visible)
        .collect();
    let mut seen = HashSet::new();
    while let Some(unit) = stack.pop() {
        if unit == parent {
            return true;
        }
        if seen.insert(unit) {
            stack.extend(
                units[unit]
                    .parents
                    .iter()
                    .copied()
                    .filter(|other| units[*other].visible),
            );
        }
    }
    false
}

/// The buses with a line in each gap, top to bottom: gap `g` lies above
/// unit row `g`, the last one below the last row. A bus has one line in the
/// gap above its unit, where all its links enter, and one in each gap below
/// a row its lane collects links from. Lines to lanes go first, outermost
/// lanes first, so the lines to the units below meet none of them on the
/// way down.
pub(super) fn gap_lines(
    buses: &[Bus],
    spot: &HashMap<usize, &Placed>,
    rows: usize,
    entries: &HashMap<usize, u16>,
) -> Vec<Vec<usize>> {
    let mut gaps = vec![Vec::<((u8, u16), usize)>::new(); rows + 1];
    for bus in buses {
        gaps[spot[&bus.to].row].push(((1, entries[&bus.to]), bus.to));
        let Some(lane) = &bus.lane else {
            continue;
        };
        for from in &bus.from {
            let exit = spot[from].row + 1;
            if exit == spot[&bus.to].row {
                continue;
            }
            let gap = &mut gaps[exit];
            if !gap.iter().any(|(_, owner)| *owner == bus.to) {
                gap.push(((0, lane.index), bus.to));
            }
        }
    }
    gaps.into_iter()
        .map(|mut gap| {
            gap.sort_unstable();
            gap.into_iter().map(|(_, bus)| bus).collect()
        })
        .collect()
}

pub(super) fn gap_height(lines: usize, tight: bool) -> u16 {
    if lines == 0 && tight {
        0
    } else {
        GAP_Y.max(lines as u16 + 2)
    }
}
