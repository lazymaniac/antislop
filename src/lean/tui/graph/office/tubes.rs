//! The pneumatic post between the rooms: what a task waits for comes to its
//! room through a tube, and so do reviews and messages.

use super::art::{Art, Paint};
use super::colors::{self, Tube};
use super::*;

/// A tube along a route of the graph, in pixels.
struct Route {
    points: Vec<(i32, i32)>,
    tube: Tube,
    /// Pixels between two parcels, and how far one travels in ten ticks.
    traffic: Option<(i32, i32)>,
    dashed: bool,
    salt: i32,
}

/// Paints the tubes, those of the room in focus on top.
pub(super) fn paint(
    art: &mut Art,
    graph: &Graph,
    shown: &[(&Edge, Vec<(u16, u16)>)],
    states: &HashMap<&str, State>,
    selected: &str,
    tick: i32,
) {
    let chosen = |key: &str| {
        graph
            .node(card_of(key).as_ref())
            .is_some_and(|node| node.key == selected)
    };
    let mut routes: Vec<(u8, Route)> = shown
        .iter()
        .map(|(edge, path)| {
            let focus = chosen(&edge.from) || chosen(&edge.to);
            let state = |key: &str| {
                let node = graph.node(card_of(key).as_ref())?;
                states.get(node.key.as_str()).copied()
            };
            let ends = (state(&edge.from), state(&edge.to));
            let (rank, route) = route(edge, path, ends, focus);
            (rank, route)
        })
        .collect();
    routes.sort_by_key(|(rank, _)| *rank);
    for (_, route) in &routes {
        route.paint(art, tick);
    }
}

/// The card at an end of an edge: a dependency ends at a task's group.
fn card_of(key: &str) -> std::borrow::Cow<'_, str> {
    match key.strip_prefix("task:") {
        Some(id) => format!("worker:{id}").into(),
        None => key.into(),
    }
}

fn route(
    edge: &Edge,
    path: &[(u16, u16)],
    (from, to): (Option<State>, Option<State>),
    focus: bool,
) -> (u8, Route) {
    let done = from == Some(State::Done);
    let live = to.is_some_and(|state| state.is_live() || state == State::Failed);
    let (rank, tube, traffic, dashed) = match edge.kind {
        Kind::Depends if focus => (4, colors::FOCUS_TUBE, done.then_some((80, 20)), !done),
        Kind::Depends if done && live => (3, colors::BUSY_TUBE, Some((150, 20)), false),
        Kind::Depends if done => (2, colors::USED_TUBE, Some((420, 15)), false),
        Kind::Depends => (1, colors::EMPTY_TUBE, None, true),
        Kind::Reviews => (0, colors::REVIEW_TUBE, live.then_some((150, 15)), false),
        Kind::Mail { recent } => (3, colors::MAIL_TUBE, recent.then_some((40, 25)), !recent),
        Kind::Supervises => (0, colors::CHARGE_TUBE, None, true),
    };
    let mut points: Vec<(i32, i32)> = path
        .iter()
        .map(|&(x, y)| (i32::from(x) * 2, i32::from(y) * 4 + 1))
        .collect();
    points.dedup();
    let salt = (seed(&edge.from) ^ seed(&edge.to)) as i32 & 0xffff;
    let route = Route {
        points,
        tube,
        traffic,
        dashed,
        salt,
    };
    (rank, route)
}

impl Route {
    fn paint(&self, art: &mut Art, tick: i32) {
        let mut along = 0;
        for pair in self.points.windows(2) {
            self.pipe(art, pair[0], pair[1], along);
            along += length(pair[0], pair[1]);
        }
        let inner = self.points.len().saturating_sub(1);
        for &(x, y) in self.points.iter().take(inner).skip(1) {
            art.rect(x - 1, y - 1, 2, 2, self.tube.glass);
        }
        self.funnel(art);
        let Some((gap, pace)) = self.traffic else {
            return;
        };
        let mut at = (tick * pace / 10 + self.salt) % gap;
        while at < along {
            if let Some((x, y)) = self.point(at) {
                art.rect(x - 2, y - 1, 5, 3, self.tube.shell);
                art.rect(x - 1, y - 1, 3, 3, self.tube.parcel);
                art.set(x, y, self.tube.shell);
            }
            at += gap;
        }
    }

    /// One straight piece; only what is on screen is walked through.
    fn pipe(&self, art: &mut Art, from: (i32, i32), to: (i32, i32), along: i32) {
        let (columns, rows) = (art.columns(), art.rows());
        let across = from.1 == to.1;
        let (start, end, visible) = if across {
            (from.0, to.0, columns)
        } else {
            (from.1, to.1, rows)
        };
        let low = start.min(end).max(visible.0 - 1);
        let high = start.max(end).min(visible.1);
        for place in low..=high {
            if self.dashed && (along + (place - start).abs()) % 6 > 3 {
                continue;
            }
            let (x, y) = if across {
                (place, from.1)
            } else {
                (from.0, place)
            };
            art.set(x, y, self.tube.glass);
        }
    }

    /// The end of the tube opens into the room.
    fn funnel(&self, art: &mut Art) {
        let [.., before, (x, y)] = self.points[..] else {
            return;
        };
        let glass = self.tube.glass;
        for (step, half) in (0..3).zip([3, 2, 1]) {
            match (x - before.0, y - before.1) {
                (0, down) if down >= 0 => art.rect(x - half, y + step, 2 * half + 1, 1, glass),
                (0, _) => art.rect(x - half, y - step, 2 * half + 1, 1, glass),
                (right, _) if right > 0 => art.rect(x + step - 1, y - half, 1, 2 * half + 1, glass),
                _ => art.rect(x - step + 1, y - half, 1, 2 * half + 1, glass),
            }
        }
    }

    /// The pixel `at` pixels from the beginning.
    fn point(&self, mut at: i32) -> Option<(i32, i32)> {
        for pair in self.points.windows(2) {
            let piece = length(pair[0], pair[1]);
            if at <= piece {
                let step = |from: i32, to: i32| from + (to - from).signum() * at;
                return Some(if pair[0].1 == pair[1].1 {
                    (step(pair[0].0, pair[1].0), pair[0].1)
                } else {
                    (pair[0].0, step(pair[0].1, pair[1].1))
                });
            }
            at -= piece;
        }
        None
    }
}

fn length(from: (i32, i32), to: (i32, i32)) -> i32 {
    (to.0 - from.0).abs() + (to.1 - from.1).abs()
}
