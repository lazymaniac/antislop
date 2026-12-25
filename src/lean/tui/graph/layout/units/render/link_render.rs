use super::super::super::*;
use super::super::build::member_keys;
use super::super::links::{is_short, spots};
use super::*;
use std::collections::HashMap;

/// The column where a unit's bus enters its frame: the middle of the top
/// border, or the port of its first desk in the office, where the middle is
/// under a speech bubble or between the desks of a team.
pub(in crate::lean::tui::graph::layout::units) fn entry_columns(
    builder: &Builder<'_>,
    units: &[Unit],
    placed: &[Placed],
    buses: &[Bus],
) -> HashMap<usize, u16> {
    let spot = spots(placed);
    buses
        .iter()
        .map(|bus| {
            let frame = spot[&bus.to];
            let x = desk_port(builder, &units[bus.to], frame).unwrap_or(frame.x + frame.width / 2);
            (bus.to, x)
        })
        .collect()
}

/// The column of a unit's first desk where its dependencies arrive and a
/// single one leaves, so that a chain of desks is joined by straight lines.
/// A unit holding the expanded card is a panel rather than a desk.
fn desk_port(builder: &Builder<'_>, unit: &Unit, frame: &Placed) -> Option<u16> {
    let expanded = builder.size.expanded_key.as_ref();
    let opened =
        expanded.is_some_and(|key| member_keys(builder.view, unit).iter().any(|k| k == key));
    (builder.graph.office && !opened).then(|| frame.x + office::PORT_X.min(frame.width / 2))
}

/// The routed dependencies of one layout: the links, their buses, the
/// buses' lines in each gap with the gaps' tops, and where each bus enters.
pub(in crate::lean::tui::graph::layout::units) struct Wiring<'a> {
    pub(in crate::lean::tui::graph::layout::units) links: &'a [Link],
    pub(in crate::lean::tui::graph::layout::units) buses: &'a [Bus],
    pub(in crate::lean::tui::graph::layout::units) gaps: &'a [Vec<usize>],
    pub(in crate::lean::tui::graph::layout::units) tops: &'a Tops,
    pub(in crate::lean::tui::graph::layout::units) entries: &'a HashMap<usize, u16>,
}

/// Each dependency leaves its parent's frame at the bottom and joins its
/// child's bus: straight down to the bus's line in the gap above the
/// child, or along the gap below the parent to the bus's lane, which takes
/// it to that line. All links into one unit share the line and its arrow.
pub(in crate::lean::tui::graph::layout::units) fn push_links(
    builder: &mut Builder<'_>,
    units: &[Unit],
    placed: &[Placed],
    wiring: &Wiring<'_>,
) {
    let Wiring {
        links,
        buses,
        gaps,
        tops,
        entries,
    } = *wiring;
    let spot = spots(placed);
    let lanes: HashMap<usize, &Lane> = buses
        .iter()
        .filter_map(|bus| Some((bus.to, bus.lane.as_ref()?)))
        .collect();
    let mut exits = exit_columns(links, &spot, &lanes, entries);
    for (number, link) in links.iter().enumerate() {
        let alone = links.iter().filter(|other| other.from == link.from).count() == 1;
        if alone && let Some(port) = desk_port(builder, &units[link.from], spot[&link.from]) {
            exits.insert(number, port);
        }
    }
    clear_entry_columns(links, &spot, entries, &mut exits);
    for (number, link) in links.iter().enumerate() {
        let (from, to) = (spot[&link.from], spot[&link.to]);
        let (px, cx) = (exits[&number], entries[&link.to]);
        let bottom = tops.units[from.row] + from.height;
        let top = tops.units[to.row];
        let target = top.saturating_sub(1);
        let entry = gap_line(gaps, tops, to.row, link.to);
        let mut path = vec![(px, bottom)];
        if is_short(link, &spot) {
            path.push((px, entry));
        } else {
            let lane = lanes[&link.to].x;
            let exit = gap_line(gaps, tops, from.row + 1, link.to);
            path.extend([(px, exit), (lane, exit), (lane, entry)]);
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
fn exit_columns(
    links: &[Link],
    spot: &HashMap<usize, &Placed>,
    lanes: &HashMap<usize, &Lane>,
    entries: &HashMap<usize, u16>,
) -> HashMap<usize, u16> {
    let mut outgoing = HashMap::<usize, Vec<(u16, usize)>>::new();
    for (number, link) in links.iter().enumerate() {
        let toward = if is_short(link, spot) {
            entries[&link.to]
        } else {
            lanes[&link.to].x
        };
        outgoing
            .entry(link.from)
            .or_default()
            .push((toward, number));
    }
    let mut columns = HashMap::new();
    for (unit, mut ends) in outgoing {
        ends.sort_unstable();
        let frame = spot[&unit];
        let (count, width) = (ends.len() as u16, frame.width.saturating_sub(1));
        for (slot, (_, link)) in ends.into_iter().enumerate() {
            columns.insert(link, frame.x + (slot as u16 + 1) * width / (count + 1));
        }
    }
    columns
}

/// A line leaving a frame in the column where another unit's line in the
/// same gap comes down would join it into a dependency that does not exist,
/// so it leaves a few columns aside.
fn clear_entry_columns(
    links: &[Link],
    spot: &HashMap<usize, &Placed>,
    entries: &HashMap<usize, u16>,
    exits: &mut HashMap<usize, u16>,
) {
    for (number, link) in links.iter().enumerate() {
        // Every line leaving a row turns in the gap right below it.
        let gap = spot[&link.from].row + 1;
        let foreign = |column: u16| {
            entries
                .iter()
                .any(|(&to, &x)| x == column && to != link.to && spot[&to].row == gap)
        };
        let wanted = exits[&number];
        if !foreign(wanted) {
            continue;
        }
        let frame = spot[&link.from];
        let inside = frame.x + 1..frame.x + frame.width.saturating_sub(1);
        let taken = |column: u16| {
            links.iter().enumerate().any(|(other, sibling)| {
                other != number && sibling.from == link.from && exits[&other] == column
            })
        };
        let free = (1..frame.width / 2)
            .flat_map(|step| [wanted.checked_sub(2 * step), wanted.checked_add(2 * step)])
            .flatten()
            .find(|&column| inside.contains(&column) && !foreign(column) && !taken(column));
        if let Some(column) = free {
            exits.insert(number, column);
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
