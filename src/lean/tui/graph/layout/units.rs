//! Lay task cards out in dependency rows centred across the viewport, with
//! the links into each unit gathered on one bus and the links that skip
//! rows routed in lanes on either side of the rows.

use super::super::*;
use super::builder::Builder;

mod build;
mod links;
mod model;
mod placement;
mod render;

use build::{layers, measure, rows, units};
use links::{assign_lanes, buses, crossed, gap_lines, lane_reserve, place_lanes, spots};
use model::{Bus, Lane, Placed, Side, Tops, Unit};
use placement::{admin_height, admin_row_height, admin_rows, admin_width, center_rows, row_tops};
use render::{entry_columns, push_admin, push_hidden, push_links, push_unit};

/// Columns between two lanes beside the rows.
const LANE_STEP: u16 = 2;
/// Layouts tried while making room for the lanes, which may need more.
const ATTEMPTS: usize = 4;

pub(super) fn place(builder: &mut Builder<'_>) {
    let units = units(builder);
    let mut buses = buses(&units);
    let (row_count, mut placed) = settle(builder, &units, &mut buses);
    let admin_rows = admin_rows(builder);
    let width = layout_width(builder, &placed, &buses, &admin_rows);
    center_rows(&mut placed, width);
    place_lanes(&mut buses, &placed, builder.graph.office);
    let spot = spots(&placed);
    let entries = entry_columns(builder, &units, &spot, &buses);
    let gaps = gap_lines(&buses, &spot, row_count, &entries);
    let mut tops = row_tops(builder, &admin_rows, &placed, &gaps, row_count);
    let height = builder.viewport.map(|(_, height)| height);
    let below = if builder.graph.office {
        // The building stands on the ground: a small one has more sky.
        let below = office::Building::rows_below(height);
        let sky = height.map_or(0, |height| height.saturating_sub(tops.bottom + below));
        if sky > 0 {
            builder.graph.building.roof += sky;
            tops = row_tops(builder, &admin_rows, &placed, &gaps, row_count);
        }
        let building = &mut builder.graph.building;
        building.x = width.saturating_sub(building.width()) / 2;
        below
    } else {
        0
    };
    push_admin(builder, &admin_rows, &tops.admin, width);
    for spot in &placed {
        push_unit(builder, &units[spot.unit], spot, tops.units[spot.row]);
    }
    push_hidden(builder, &units);
    let wiring = Wiring {
        spot,
        entries,
        gaps,
        tops: &tops,
    };
    push_links(builder, &units, &buses, &wiring);
    if builder.graph.office {
        let Graph {
            building, nodes, ..
        } = &mut builder.graph;
        building.furnish(nodes, tops.bottom, height);
    }
    builder.graph.width = width;
    builder.graph.height = tops.bottom + below;
}

struct Wiring<'a> {
    spot: HashMap<usize, &'a Placed>,
    entries: HashMap<usize, u16>,
    gaps: Vec<Vec<usize>>,
    tops: &'a Tops,
}

/// Wrap and measure again only if the lanes need more room. Reserving
/// columns can move a card down a row, changing which links need lanes.
fn settle(builder: &mut Builder<'_>, units: &[Unit], buses: &mut [Bus]) -> (usize, Vec<Placed>) {
    let layers = layers(builder, units);
    let mut reserve = 0;
    let mut attempt = 0;
    loop {
        let rows = rows(builder, units, &layers, reserve);
        if builder.graph.office {
            plan_building(builder, &rows);
        }
        let placed = measure(builder, units, &rows);
        assign_lanes(buses, &placed);
        let need = lane_reserve(buses, builder.graph.office);
        attempt += 1;
        if attempt == ATTEMPTS || need <= reserve {
            return (rows.len(), placed);
        }
        reserve = need;
        if let Some((width, _)) = builder.viewport {
            builder.size.reserve_columns(width, 2 * reserve);
        }
    }
}

/// As many places on every floor as the busiest one needs, and room for two
/// at least: nobody likes an office without a kitchen.
fn plan_building(builder: &mut Builder<'_>, rows: &[Vec<usize>]) {
    let across = builder.size.across.unwrap_or(1);
    let busiest = rows
        .iter()
        .map(Vec::len)
        .chain(admin_rows(builder).iter().map(Vec::len))
        .max()
        .unwrap_or(0);
    builder.graph.building = office::Building {
        room: builder.size.w,
        slots: across.min(busiest.max(2)) as u16,
        roof: office::roof_rows(builder.viewport.map(|(_, height)| height)),
        ..Default::default()
    };
}

/// The width the rows are centred in: the viewport's, so the graph never
/// scrolls sideways, unless a row and the lanes beside it cannot fit.
/// Without a viewport, the widest row with its margins.
fn layout_width(
    builder: &Builder<'_>,
    placed: &[Placed],
    buses: &[Bus],
    admin: &[Vec<&str>],
) -> u16 {
    let office = builder.graph.office;
    let reserve = lane_reserve(buses, office);
    let building = office.then(|| builder.graph.building.width() + 2 * reserve);
    let margin = if builder.viewport.is_some() {
        0
    } else {
        MARGIN
    };
    let needed = placed
        .chunk_by(|a, b| a.row == b.row)
        .map(|row| {
            let spot = &row[0];
            let side = if crossed(buses, spot.row) {
                reserve
            } else {
                margin
            };
            spot.band.1 + 2 * side
        })
        .chain(
            admin
                .iter()
                .map(|row| admin_width(&builder.size, row) + 2 * margin),
        )
        .chain(building)
        .max()
        .unwrap_or(0);
    builder
        .viewport
        .map_or(needed, |(width, _)| width.max(needed))
}
