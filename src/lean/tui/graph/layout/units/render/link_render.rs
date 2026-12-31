use super::super::super::*;
use super::*;
use std::collections::HashMap;

/// The column where a unit's bus enters its frame: the middle of the top
/// border, or the port of its first room in the office, where the middle is
/// under a speech bubble or between the rooms of a team.
pub(in crate::lean::tui::graph::layout::units) fn entry_columns(
    builder: &Builder<'_>,
    units: &[Unit],
    spot: &HashMap<usize, &Placed>,
    buses: &[Bus],
) -> HashMap<usize, u16> {
    buses
        .iter()
        .map(|bus| {
            let frame = spot[&bus.to];
            let x = room_port(builder, &units[bus.to], frame).unwrap_or(frame.x + frame.width / 2);
            (bus.to, x)
        })
        .collect()
}

/// The column of a unit's first room where its dependencies arrive and a
/// single one leaves, so that a chain of rooms is joined by straight lines.
/// A unit holding the expanded card is a panel rather than a room.
fn room_port(builder: &Builder<'_>, unit: &Unit, frame: &Placed) -> Option<u16> {
    (builder.graph.office && !unit.expanded).then(|| frame.x + office::PORT_X.min(frame.width / 2))
}

struct Link {
    from: usize,
    to: usize,
    exit: u16,
    /// Only links skipping the gap directly above their child take a lane.
    lane: Option<u16>,
}

/// Each dependency leaves its parent's frame at the bottom and joins its
/// child's bus: straight down to the bus's line in the gap above the
/// child, or along the gap below the parent to the bus's lane, which takes
/// it to that line. All links into one unit share the line and its arrow.
pub(in crate::lean::tui::graph::layout::units) fn push_links(
    builder: &mut Builder<'_>,
    units: &[Unit],
    buses: &[Bus],
    wiring: &Wiring<'_>,
) {
    let Wiring {
        spot,
        gaps,
        tops,
        entries,
    } = wiring;
    for link in routed_links(builder, units, buses, wiring) {
        let (from, to) = (spot[&link.from], spot[&link.to]);
        let (px, cx) = (link.exit, entries[&link.to]);
        let bottom = tops.units[from.row] + from.height;
        let top = tops.units[to.row];
        let target = top.saturating_sub(1);
        let entry = gap_line(gaps, tops, to.row, link.to);
        let mut path = vec![(px, bottom)];
        if let Some(lane) = link.lane {
            let exit = gap_line(gaps, tops, from.row + 1, link.to);
            path.extend([(px, exit), (lane, exit), (lane, entry)]);
        } else {
            path.push((px, entry));
        }
        path.extend([(cx, entry), (cx, target)]);
        let task = |unit: usize| format!("task:{}", builder.view.tasks[units[unit].task].id);
        let (from, to) = (task(link.from), task(link.to));
        builder.graph.edges.push(Edge {
            from,
            to,
            kind: Kind::Depends,
            label: None,
            path: Some(path),
        });
    }
}

/// Where each link leaves its parent: the links out of one frame spread
/// along its bottom border in the order of the columns they head for, so
/// they do not cross on the way.
fn routed_links(
    builder: &Builder<'_>,
    units: &[Unit],
    buses: &[Bus],
    wiring: &Wiring<'_>,
) -> Vec<Link> {
    let mut links = Vec::new();
    let mut outgoing = vec![Vec::new(); units.len()];
    for bus in buses {
        let to = bus.to;
        for &from in &bus.from {
            let adjacent = wiring.spot[&from].row + 1 == wiring.spot[&to].row;
            let lane = bus.lane.as_ref().filter(|_| !adjacent).map(|lane| lane.x);
            let toward = lane.unwrap_or(wiring.entries[&to]);
            outgoing[from].push((toward, links.len()));
            links.push(Link {
                from,
                to,
                lane,
                exit: 0,
            });
        }
    }
    for (unit, ends) in outgoing
        .iter_mut()
        .enumerate()
        .filter(|(_, ends)| !ends.is_empty())
    {
        let frame = wiring.spot[&unit];
        if let [(_, link)] = ends[..]
            && let Some(port) = room_port(builder, &units[unit], frame)
        {
            links[link].exit = port;
            continue;
        }
        ends.sort_unstable();
        let width = frame.width.saturating_sub(1);
        for (slot, &(_, link)) in ends.iter().enumerate() {
            links[link].exit = frame.x + (slot as u16 + 1) * width / (ends.len() as u16 + 1);
        }
    }
    clear_entry_columns(&mut links, &outgoing, wiring);
    links
}

/// A line leaving a frame in the column where another unit's line in the
/// same gap comes down would join it into a dependency that does not exist,
/// so it leaves a few columns aside.
fn clear_entry_columns(links: &mut [Link], outgoing: &[Vec<(u16, usize)>], wiring: &Wiring<'_>) {
    for number in 0..links.len() {
        let link = &links[number];
        let frame = wiring.spot[&link.from];
        let gap = frame.row + 1;
        let foreign = |column| {
            wiring.gaps[gap].iter().any(|to| {
                *to != link.to && wiring.spot[to].row == gap && wiring.entries[to] == column
            })
        };
        let wanted = link.exit;
        if !foreign(wanted) {
            continue;
        }
        let inside = frame.x + 1..frame.x + frame.width.saturating_sub(1);
        let taken = |column| {
            outgoing[link.from]
                .iter()
                .any(|&(_, other)| links[other].exit == column)
        };
        let free = (1..frame.width / 2)
            .flat_map(|step| [wanted.checked_sub(2 * step), wanted.checked_add(2 * step)])
            .flatten()
            .find(|&column| inside.contains(&column) && !foreign(column) && !taken(column));
        if let Some(column) = free {
            links[number].exit = column;
        }
    }
}

/// The row of the bus's line in `gap`.
fn gap_line(gaps: &[Vec<usize>], tops: &Tops, gap: usize, bus: usize) -> u16 {
    let index = gaps[gap]
        .iter()
        .position(|other| *other == bus)
        .unwrap_or(0);
    tops.gaps[gap] + 1 + index as u16
}
