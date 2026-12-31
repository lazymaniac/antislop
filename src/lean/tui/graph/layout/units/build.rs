use super::*;
use std::collections::{BTreeMap, HashMap};

pub(super) fn units(builder: &Builder<'_>) -> Vec<Unit> {
    let (mut units, unit_of) = unit_skeleton(builder);
    populate_units(builder, &mut units, &unit_of);
    units
}

fn unit_skeleton(builder: &Builder<'_>) -> (Vec<Unit>, HashMap<usize, usize>) {
    let mut unit_of = HashMap::new();
    let mut units = Vec::new();
    for work in &builder.graph.work.units {
        let Some(task) = work
            .task
            .as_deref()
            .and_then(|id| builder.index.get(id).copied())
        else {
            continue;
        };
        let mut members = work.stages.iter().map(|stage| &stage.id.0);
        let mut tasks: Vec<_> = members
            .clone()
            .filter_map(|key| key.split_once(':'))
            .filter_map(|(_, id)| builder.index.get(id).copied())
            .collect();
        tasks.sort_unstable();
        tasks.dedup();
        for member in &tasks {
            unit_of.insert(*member, units.len());
        }
        units.push(Unit {
            task,
            tasks,
            card: work.card.clone(),
            parents: Vec::new(),
            visible: members.clone().any(|key| builder.matches_query(key)),
            expanded: members.any(|key| builder.size.expanded_key.as_ref() == Some(key)),
            folded: folded(builder, task, &work.card),
        });
    }
    (units, unit_of)
}

fn populate_units(builder: &Builder<'_>, units: &mut [Unit], unit_of: &HashMap<usize, usize>) {
    let tasks = &builder.view.tasks;
    for (number, unit) in units.iter_mut().enumerate() {
        let members = unit.tasks.iter().copied();
        let mut parents: Vec<usize> = members
            .flat_map(|member| &tasks[member].depends_on)
            .filter_map(|id| builder.index.get(id.as_str()))
            .filter_map(|task| unit_of.get(task).copied())
            .filter(|parent| *parent != number)
            .collect();
        parents.sort_unstable();
        parents.dedup();
        unit.parents = parents;
    }
}

/// A finished task's cards are folded to their identity rows, and in the
/// office the room of whoever rests is closed; toggling a card (`z`) flips
/// that, unfolding a finished one or folding a running one.
fn folded(builder: &Builder<'_>, index: usize, card: &str) -> bool {
    let task = &builder.view.tasks[index];
    let toggled = builder.graph.collapsed.contains(&task.id)
        || builder
            .graph
            .collapsed
            .contains(&format!("task:{}", task.id));
    if builder.graph.office {
        return builder.is_closed(card, toggled);
    }
    let finished = matches!(
        task.status.as_str(),
        "approved" | "skipped" | "cancelled" | "revised"
    );
    finished != toggled
}

/// Group visible units by state or dependency depth, then order each layer
/// under its parents. Positions here are within a layer, before any wrapping,
/// so a narrower layout can reuse the same order.
pub(super) fn layers(builder: &Builder<'_>, units: &[Unit]) -> Vec<Vec<usize>> {
    let depth = match builder.graph.grouping {
        GroupingMode::Status => status_layers(builder, units),
        GroupingMode::Dependency => dependency_layers(units),
    };
    let mut layers = BTreeMap::<u16, Vec<usize>>::new();
    for (number, unit) in units.iter().enumerate() {
        if unit.visible {
            layers.entry(depth[number]).or_default().push(number);
        }
    }
    let mut positions = vec![None; units.len()];
    let mut centers = vec![f64::MAX; units.len()];
    for layer in layers.values_mut() {
        for &number in layer.iter() {
            if let Some(center) = parent_position(&units[number], &positions) {
                centers[number] = center;
            }
        }
        layer.sort_by(|&a, &b| centers[a].total_cmp(&centers[b]));
        for (slot, &number) in layer.iter().enumerate() {
            positions[number] = Some(slot);
        }
    }
    layers.into_values().collect()
}

fn parent_position(unit: &Unit, positions: &[Option<usize>]) -> Option<f64> {
    let mut total = 0.0;
    let mut count = 0;
    for slot in unit.parents.iter().filter_map(|&parent| positions[parent]) {
        total += slot as f64;
        count += 1;
    }
    (count > 0).then(|| total / f64::from(count))
}

fn status_layers(builder: &Builder<'_>, units: &[Unit]) -> Vec<u16> {
    units
        .iter()
        .map(|unit| match builder.view.tasks[unit.task].status.as_str() {
            "proposed" | "queued" => 0,
            "working" | "reviewing" => 1,
            "approved" => 2,
            _ => 3,
        })
        .collect()
}

fn dependency_layers(units: &[Unit]) -> Vec<u16> {
    let mut layer = vec![0u16; units.len()];
    let mut pending: Vec<usize> = units.iter().map(|unit| unit.parents.len()).collect();
    let mut children = vec![Vec::new(); units.len()];
    for (child, unit) in units.iter().enumerate() {
        for &parent in &unit.parents {
            children[parent].push(child);
        }
    }
    let mut queue: std::collections::VecDeque<usize> = (0..units.len())
        .filter(|unit| pending[*unit] == 0)
        .collect();
    while let Some(parent) = queue.pop_front() {
        for &child in &children[parent] {
            layer[child] = layer[child].max(layer[parent] + 1);
            pending[child] -= 1;
            if pending[child] == 0 {
                queue.push_back(child);
            }
        }
    }
    layer
}

/// Wrap each ordered layer within the space left by the lanes on both sides.
pub(super) fn rows(
    builder: &Builder<'_>,
    units: &[Unit],
    layers: &[Vec<usize>],
    reserve: u16,
) -> Vec<Vec<usize>> {
    let limit = builder.viewport.map_or(u16::MAX, |(width, _)| {
        width.saturating_sub((MARGIN + GAP_X).max(2 * reserve))
    });
    let mut rows = Vec::new();
    for layer in layers {
        let mut row = Vec::new();
        let mut used = 0u16;
        for &unit in layer {
            let width = builder.size.width(&units[unit].card, false);
            let next = used.saturating_add(GAP_X + width);
            let full = match builder.size.across {
                Some(rooms) => row.len() >= rooms,
                None => next > limit,
            };
            if !row.is_empty() && full {
                rows.push(std::mem::take(&mut row));
            }
            used = if row.is_empty() { width } else { next };
            row.push(unit);
        }
        rows.push(row);
    }
    isolate_expanded_unit(units, &mut rows);
    rows
}

/// Give the unit containing the expanded card its own measured row. Its
/// height can then grow without sharing a vertical band with other units.
fn isolate_expanded_unit(units: &[Unit], rows: &mut Vec<Vec<usize>>) {
    let Some(unit) = units.iter().position(|unit| unit.expanded) else {
        return;
    };
    let Some(row) = rows.iter().position(|row| row.contains(&unit)) else {
        return;
    };
    if rows[row].len() == 1 {
        return;
    }
    rows[row].retain(|member| *member != unit);
    let next_row = row + 1;
    rows.insert(next_row, vec![unit]);
}

fn card_height(builder: &Builder<'_>, unit: &Unit, width: u16) -> u16 {
    if builder.size.expanded_key.as_ref() == Some(&unit.card) {
        let height = builder.size.expanded_h;
        card_content::height(builder.view, &unit.card, width, height, false).max(height)
    } else {
        match (builder.graph.office, unit.folded) {
            (false, false) => 8,
            (false, true) => 4,
            (true, false) => office::ROOM_HEIGHT,
            (true, true) => office::CLOSED_HEIGHT,
        }
    }
}

pub(super) fn measure(builder: &Builder<'_>, units: &[Unit], rows: &[Vec<usize>]) -> Vec<Placed> {
    let mut placed: Vec<Placed> = Vec::new();
    for (row, members) in rows.iter().enumerate() {
        let mut x = 0;
        let first = placed.len();
        for &unit in members {
            let width = builder.size.width(&units[unit].card, false);
            placed.push(Placed {
                unit,
                row,
                x,
                width,
                height: card_height(builder, &units[unit], width),
                band: (0, 0),
            });
            x += width + GAP_X;
        }
        let right = x.saturating_sub(GAP_X);
        for spot in &mut placed[first..] {
            spot.band = (0, right);
        }
    }
    if builder.graph.office {
        assign_rooms(builder, units, &mut placed);
    }
    placed
}

/// On a floor of the office every unit gets one of the building's places,
/// below what it depends on if it can, and all rooms are equally high. The
/// expanded card has its row to itself.
fn assign_rooms(builder: &Builder<'_>, units: &[Unit], placed: &mut [Placed]) {
    let building = &builder.graph.building;
    let width = building.width();
    let mut slot_of = vec![None; units.len()];
    for floor in placed.chunk_by_mut(|a, b| a.row == b.row) {
        if floor.iter().any(|spot| spot.width != building.room) {
            continue;
        }
        let wanted: Vec<Option<f64>> = floor
            .iter()
            .map(|spot| parent_position(&units[spot.unit], &slot_of))
            .collect();
        let slots = office::assign_slots(&wanted, building.slots.into(), floor[0].row);
        let height = floor.iter().map(|spot| spot.height).max().unwrap_or(0);
        for (spot, slot) in floor.iter_mut().zip(slots) {
            slot_of[spot.unit] = Some(slot);
            spot.x = building.column(slot as u16);
            spot.height = height;
            spot.band = (0, width);
        }
    }
}
