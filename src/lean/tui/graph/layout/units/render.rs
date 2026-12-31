use super::*;
use std::collections::HashMap;

mod link_render;
pub(super) use link_render::{entry_columns, push_links};

pub(super) fn push_admin(builder: &mut Builder<'_>, rows: &[Vec<&str>], tops: &[u16], width: u16) {
    let mut shown = HashMap::<&str, (u16, u16, u16)>::new();
    let expanded = builder.size.expanded_key.as_deref();
    for (floor, (row, &y)) in rows.iter().zip(tops).enumerate() {
        let floor_height = admin_row_height(builder, row);
        if builder.graph.office && !row.iter().any(|key| expanded == Some(*key)) {
            let building = &builder.graph.building;
            let side = if is_final_review(row[0]) { floor } else { 0 };
            let slots = office::assign_slots(&vec![None; row.len()], building.slots.into(), side);
            for (key, slot) in row.iter().zip(slots) {
                shown.insert(*key, (building.column(slot as u16), y, floor_height));
            }
            continue;
        }
        let x = width.saturating_sub(admin_width(&builder.size, row)) / 2;
        let mut offset = 0;
        for key in row {
            shown.insert(*key, (x + offset, y, admin_height(builder, key)));
            offset += builder.size.width(key, true) + GAP_X;
        }
    }
    let admin = builder.admin.clone();
    for (key, _) in admin {
        let spot = shown.get(key).copied();
        builder.graph.nodes.push(Node {
            key: key.to_owned(),
            x: spot.map_or(0, |(x, _, _)| x),
            y: spot.map_or(0, |(_, y, _)| y),
            width: builder.size.width(key, true),
            height: spot.map_or_else(|| admin_height(builder, key), |(_, _, height)| height),
            visible: spot.is_some(),
            group: None,
            collapsed: false,
        });
    }
}

/// The frame and the card share the bounds measured for this task.
pub(super) fn push_unit(builder: &mut Builder<'_>, unit: &Unit, spot: &Placed, top: u16) {
    let task = &builder.view.tasks[unit.task];
    let group = format!("task:{}", task.id);
    builder.graph.frames.push(Frame {
        key: group.clone(),
        task: task.id.clone(),
        x: spot.x,
        y: top,
        width: spot.width,
        height: spot.height,
        visible: true,
    });
    builder.graph.nodes.push(Node {
        key: unit.card.clone(),
        x: spot.x,
        y: top,
        width: spot.width,
        height: spot.height,
        visible: true,
        group: Some(group),
        collapsed: unit.folded,
    });
}

/// Units the scope leaves out keep their cards, hidden, so a selection on
/// them can be told apart from one that no longer exists.
pub(super) fn push_hidden(builder: &mut Builder<'_>, units: &[Unit]) {
    for unit in units.iter().filter(|unit| !unit.visible) {
        let group = format!("task:{}", builder.view.tasks[unit.task].id);
        builder.graph.nodes.push(Node {
            key: unit.card.clone(),
            x: 0,
            y: 0,
            width: builder.size.width(&unit.card, false),
            height: builder.size.h,
            visible: false,
            group: Some(group),
            collapsed: unit.folded,
        });
    }
}
