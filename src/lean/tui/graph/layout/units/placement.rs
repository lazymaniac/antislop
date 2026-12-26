use super::links::gap_height;
use super::*;

/// Preparation and final review occupy separate rows, in workflow order.
pub(super) fn admin_rows<'a>(builder: &Builder<'a>) -> Vec<Vec<&'a str>> {
    let visible: Vec<&str> = builder
        .admin
        .iter()
        .filter(|(_, visible)| *visible)
        .map(|(key, _)| *key)
        .collect();
    let expanded = builder.size.expanded_key.as_deref();
    let expands = visible.iter().any(|key| expanded == Some(*key));
    let max_width = visible
        .iter()
        .map(|key| builder.size.width(key, true))
        .max()
        .unwrap_or(builder.size.admin_w);
    let across = match builder.size.across {
        Some(rooms) if !expands => rooms,
        _ => builder.viewport.map_or(visible.len().max(1), |(width, _)| {
            usize::from(width.saturating_sub(MARGIN) / (max_width + GAP_X)).max(1)
        }),
    };
    let mut rows: Vec<Vec<&str>> = Vec::new();
    for key in visible {
        if let Some(row) = rows.last_mut()
            && row.len() < across
            && is_final_review(row[0]) == is_final_review(key)
        {
            row.push(key);
        } else {
            rows.push(vec![key]);
        }
    }
    rows
}

pub(super) fn admin_width(size: &Size, row: &[&str]) -> u16 {
    row.iter().map(|key| size.width(key, true)).sum::<u16>()
        + (row.len() as u16).saturating_sub(1) * GAP_X
}

/// Centre every row across `width`.
pub(super) fn center_rows(placed: &mut [Placed], width: u16) {
    for spot in placed.iter_mut() {
        let left = width.saturating_sub(spot.band.1) / 2;
        spot.x += left;
        spot.band = (left, left + spot.band.1);
    }
}

pub(super) fn row_tops(
    builder: &Builder<'_>,
    admin: &[Vec<&str>],
    placed: &[Placed],
    gaps: &[Vec<usize>],
    rows: usize,
) -> Tops {
    let split = admin.partition_point(|row| !is_final_review(row[0]));
    let expanded_admin = builder
        .size
        .expanded_key
        .as_deref()
        .is_some_and(|expanded| admin.iter().any(|row| row.contains(&expanded)));
    let (mut admin_tops, y) = admin_row_tops(
        builder,
        &admin[..split],
        builder.graph.building.roof + u16::from(expanded_admin),
    );
    let heights = row_heights(placed, rows);
    let low = |height: u16| builder.graph.office && office::is_closed(height);
    let slabs: Vec<bool> = (0..rows)
        .map(|row| row > 0 && low(heights[row - 1]) && low(heights[row]))
        .collect();
    let (unit_tops, gap_tops, mut bottom) = content_tops(&heights, gaps, &slabs, split == 0, y);
    if split < admin.len() && (split > 0 || rows > 0) {
        bottom += GAP_Y;
    }
    let (review_tops, bottom) = admin_row_tops(builder, &admin[split..], bottom);
    admin_tops.extend(review_tops);
    Tops {
        admin: admin_tops,
        units: unit_tops,
        gaps: gap_tops,
        bottom,
    }
}

pub(super) fn admin_height(builder: &Builder<'_>, key: &str) -> u16 {
    let compact = match builder.graph.office {
        true if builder.is_closed(key, false) => office::CLOSED_HEIGHT,
        true => office::ROOM_HEIGHT,
        false => 8,
    };
    if builder.size.expanded_key.as_deref() == Some(key) {
        compact.max(builder.size.layout_height(key, true))
    } else {
        compact
    }
}

/// The rooms of one floor are equally high.
pub(super) fn admin_row_height(builder: &Builder<'_>, row: &[&str]) -> u16 {
    let heights = row.iter().map(|key| admin_height(builder, key));
    heights.max().unwrap_or(0)
}

fn admin_row_tops(builder: &Builder<'_>, admin: &[Vec<&str>], mut y: u16) -> (Vec<u16>, u16) {
    let mut tops = Vec::new();
    for (index, row) in admin.iter().enumerate() {
        if index > 0 {
            y += GAP_Y;
        }
        tops.push(y);
        y += admin_row_height(builder, row);
    }
    (tops, y)
}

fn row_heights(placed: &[Placed], rows: usize) -> Vec<u16> {
    let mut heights = vec![0u16; rows];
    for spot in placed {
        heights[spot.row] = heights[spot.row].max(spot.height);
    }
    heights
}

/// `slabs` tells where nobody speaks in the gap above a row, because both
/// floors at it are closed.
fn content_tops(
    heights: &[u16],
    gaps: &[Vec<usize>],
    slabs: &[bool],
    no_admin: bool,
    mut y: u16,
) -> (Vec<u16>, Vec<u16>, u16) {
    let mut units = Vec::new();
    let mut gap_tops = Vec::new();
    for (row, height) in heights.iter().enumerate() {
        let lines = gaps[row].len();
        if slabs[row] {
            // The first tube runs right below the floor above.
            gap_tops.push(y - 1);
            y += lines as u16 + 1;
        } else {
            gap_tops.push(y);
            y += gap_height(lines, row == 0 && no_admin);
        }
        units.push(y);
        y += height;
    }
    gap_tops.push(y);
    if let Some(below) = gaps.last().filter(|below| !below.is_empty()) {
        y += gap_height(below.len(), false);
    }
    (units, gap_tops, y)
}
