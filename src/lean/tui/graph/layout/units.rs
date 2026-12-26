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

use build::{layers, measure, member_keys, rows, shown_members, units};
use links::{buses, crossed, gap_lines, lane_reserve, links, place_lanes};
use model::{Bus, Lane, Link, Placed, Side, Tops, Unit};
use placement::{admin_height, admin_row_height, admin_rows, admin_width, center_rows, row_tops};
use render::{Wiring, entry_columns, push_admin, push_hidden, push_links, push_unit};

fn shares_expanded_frame(builder: &Builder<'_>, unit: &Unit) -> bool {
    let shown = shown_members(builder, unit);
    builder.viewport.is_some()
        && builder.step == FULL_STEP
        && shown.len() == 1
        && builder.size.expanded_key.as_deref() == Some(shown[0].0.as_str())
}

/// Rows between a frame's border and its cards.
const FRAME_Y: u16 = 0;
/// Columns between two lanes beside the rows.
const LANE_STEP: u16 = 2;
/// Layouts tried while making room for the lanes, which may need more.
const ATTEMPTS: usize = 4;

pub(super) fn place(builder: &mut Builder<'_>) {
    let units = units(builder);
    let Arrangement {
        rows,
        mut placed,
        links,
        mut buses,
    } = settle(builder, &units);
    let admin_rows = admin_rows(builder);
    let width = layout_width(builder, &placed, &buses, &admin_rows);
    center_rows(&mut placed, width);
    place_lanes(&mut buses, &placed, builder.graph.office);
    let entries = entry_columns(builder, &units, &placed, &buses);
    let gaps = gap_lines(&links, &buses, &placed, rows.len(), &entries);
    let mut tops = row_tops(builder, &admin_rows, &placed, &gaps, rows.len());
    let height = builder.viewport.map(|(_, height)| height);
    let below = if builder.graph.office {
        // The building stands on the ground: a small one has more sky.
        let below = office::Building::rows_below(height);
        let sky = height.map_or(0, |height| height.saturating_sub(tops.bottom + below));
        if sky > 0 {
            builder.graph.building.roof += sky;
            tops = row_tops(builder, &admin_rows, &placed, &gaps, rows.len());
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
    push_hidden(builder, &units, &placed);
    let wiring = Wiring {
        links: &links,
        buses: &buses,
        gaps: &gaps,
        tops: &tops,
        entries: &entries,
    };
    push_links(builder, &units, &placed, &wiring);
    if builder.graph.office {
        let Graph {
            building, nodes, ..
        } = &mut builder.graph;
        building.furnish(nodes, tops.bottom, height);
    }
    builder.graph.width = width;
    builder.graph.height = tops.bottom + below;
}

struct Arrangement {
    rows: Vec<Vec<usize>>,
    placed: Vec<Placed>,
    links: Vec<Link>,
    buses: Vec<Bus>,
}

/// Arrange the units, then again with room kept for the lanes on both
/// sides of the rows, until the lanes fit the room they have.
fn settle(builder: &mut Builder<'_>, units: &[Unit]) -> Arrangement {
    let (mut reserve, mut narrowed) = (0, false);
    let mut attempt = 0;
    loop {
        resize(builder, units, reserve);
        let arrangement = arrange(builder, units);
        let need = lane_reserve(&arrangement.buses, builder.graph.office);
        // The lanes passing the expanded card take room it had.
        let crossing = expanded_row(builder, units, &arrangement.placed)
            .is_some_and(|row| crossed(&arrangement.buses, row));
        attempt += 1;
        if attempt == ATTEMPTS || (need <= reserve && (narrowed || !crossing)) {
            return arrangement;
        }
        reserve = reserve.max(need);
        narrowed |= crossing;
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

fn arrange(builder: &mut Builder<'_>, units: &[Unit]) -> Arrangement {
    let rows = rows(builder, units, &layers(builder, units));
    if builder.graph.office {
        plan_building(builder, &rows);
    }
    let placed = measure(builder, units, &rows);
    let links = links(units, &placed);
    let buses = buses(&links, &placed);
    Arrangement {
        rows,
        placed,
        links,
        buses,
    }
}

/// Size the cards for `reserve` columns kept clear on either side of the
/// rows; the expanded card narrows too when a lane passes its row.
fn resize(builder: &mut Builder<'_>, units: &[Unit], reserve: u16) {
    builder.size = Size::fit(
        builder.viewport,
        builder.size.expanded_key.clone(),
        builder.graph.office,
    )
    .animated(builder.step);
    builder.lanes = reserve;
    if let (Some((width, _)), true) = (builder.viewport, reserve > 0) {
        builder.size.reserve_columns(width, 2 * reserve);
    }
    fit_expanded_card(builder, units);
}

/// Fit the expanded card and its unit frame inside the viewport's one-cell margin.
fn fit_expanded_card(builder: &mut Builder<'_>, units: &[Unit]) {
    let (Some((width, height)), Some(expanded)) =
        (builder.viewport, builder.size.expanded_key.clone())
    else {
        return;
    };
    let in_unit = units
        .iter()
        .any(|unit| member_keys(builder.view, unit).contains(&expanded));
    let (frame_x, frame_y) = if in_unit && builder.step < FULL_STEP {
        (2 * FRAME_X, 2 * FRAME_Y)
    } else {
        (0, 0)
    };
    // A task card shares its outer frame's border while expanded. The
    // ordinary cards still use FRAME_X/FRAME_Y inside their frame.
    builder.size.limit_expanded_width(
        width.saturating_sub(2).saturating_sub(frame_x),
        height.saturating_sub(2).saturating_sub(frame_y),
    );
}

/// The row of the unit holding the expanded card.
fn expanded_row(builder: &Builder<'_>, units: &[Unit], placed: &[Placed]) -> Option<usize> {
    let expanded = builder.size.expanded_key.as_deref()?;
    placed
        .iter()
        .find(|spot| {
            member_keys(builder.view, &units[spot.unit])
                .iter()
                .any(|key| key == expanded)
        })
        .map(|spot| spot.row)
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
    let rows: std::collections::BTreeMap<usize, u16> =
        placed.iter().map(|spot| (spot.row, spot.band.1)).collect();
    let building = office.then(|| builder.graph.building.width() + 2 * reserve);
    let margin = |row: usize| {
        if crossed(buses, row) {
            reserve
        } else if builder.viewport.is_some() {
            0
        } else {
            MARGIN
        }
    };
    let needed = rows
        .iter()
        .map(|(&row, &width)| width + 2 * margin(row))
        .chain(admin.iter().map(|row| {
            admin_width(&builder.size, row)
                + if builder.viewport.is_some() {
                    0
                } else {
                    2 * MARGIN
                }
        }))
        .chain(building)
        .max()
        .unwrap_or(0);
    builder
        .viewport
        .map_or(needed, |(width, _)| width.max(needed))
}
