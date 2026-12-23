//! The optional "office" look of the graph: one room where every work unit
//! has a desk and the person behind it does what the agent is doing.
//!
//! Desks and people have the colors and the light. Everything else is
//! decoration: dim silhouettes far behind the desks, which may move but never
//! speak, shine or cover anything.

use super::*;
use crate::lean::native::Doing;
use crate::lean::tasks::status;
use crate::lean::tui::theme::rendering_variable;
use crate::lean::tui::view::{TaskRow, status_label};
use crate::lean::tui::work_units::WorkUnit;

mod colors;
mod desk;
mod figures;
mod furniture;
mod gadgets;
mod octants;
mod people;
mod pixmap;
mod quips;
mod scene;
mod stage;

use people::{Job, Pose};
use pixmap::{Pixels, Rgb};
use quips::Topic;
pub(super) use scene::wall_rows;
use scene::{Corner, Dice, Passer, Scene};
use stage::Stage;

/// Where a bubble starts: right of the head, in columns from the desk's edge.
const BUBBLE_X: i32 = 28;
/// The column of a desk where the lines of dependencies meet it: right of
/// the head and left of the bubble.
pub(super) const PORT_X: u16 = BUBBLE_X as u16 - 3;
/// A desk in cells: whoever sits behind it, then two rows of text.
pub(super) const DESK_HEIGHT: u16 = 10;
/// A finished task keeps its desk, but only the desk.
pub(super) const EMPTY_DESK_HEIGHT: u16 = 7;
pub(super) const MIN_DESK_WIDTH: u16 = 50;
pub(super) const MAX_DESK_WIDTH: u16 = 60;
/// Viewports the open space needs; smaller ones keep the classic cards.
const MIN_VIEWPORT: (u16, u16) = (54, 14);
/// Ticks are tenths of a second.
const TICKS_PER_FRAME: u64 = 3;
const TICKS_PER_QUIP: u64 = 300;

pub(super) fn fits(viewport: Option<(u16, u16)>) -> bool {
    viewport.is_none_or(|(width, height)| width >= MIN_VIEWPORT.0 && height >= MIN_VIEWPORT.1)
}

/// Why somebody sits there the way they do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mood {
    Working,
    Asking,
    Trouble,
    Queued,
    Idle,
    Done,
}

impl Mood {
    /// Something happens here, or should.
    fn is_live(self) -> bool {
        matches!(self, Self::Working | Self::Asking | Self::Trouble)
    }
}

struct Person {
    job: Job,
    mood: Mood,
    pose: Pose,
    seed: u64,
    frame: u64,
}

fn seed(key: &str) -> u64 {
    // FNV-1a: neighbouring task ids must not look alike.
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    }) >> 8
}

/// The office position of a stage: its role, and for a task the work's kind.
fn job(view: &View, stage: &str) -> Job {
    if let Some((id, reviewer)) = crate::lean::task_role(stage) {
        if reviewer {
            return Job::QualityInspector;
        }
        let kind = view
            .tasks
            .iter()
            .find(|task| task.id == id)
            .map_or("", |task| task.kind.as_str());
        return match kind {
            "options" => Job::Consultant,
            "planning" | "orchestration" => Job::ProjectManager,
            "architecture" => Job::Architect,
            "code_quality" => Job::Janitor,
            "testing" => Job::Tester,
            "security_performance" => Job::Security,
            "research" => Job::Intern,
            "writing" => Job::Copywriter,
            "analysis" => Job::Accountant,
            "delivery" => Job::Warehouse,
            "ui_design" => Job::Designer,
            _ => Job::Developer,
        };
    }
    match stage {
        ORCHESTRATOR => Job::Manager,
        crate::lean::COMMENT_ORCHESTRATOR => Job::Assistant,
        crate::lean::PLANNER => Job::ProjectManager,
        PLAN_REVIEWER => Job::HumanResources,
        AUDITOR => Job::Auditor,
        other if other.contains("architecture") => Job::Architect,
        other if other.contains("test") => Job::Tester,
        other if other.contains("analysis") || other.contains("dependencies") => Job::Accountant,
        _ => Job::Intern,
    }
}

fn mood(view: &View, unit: &WorkUnit, stage: &str) -> Mood {
    if unit.decisions(view) > 0 {
        return Mood::Asking;
    }
    match unit.health(view) {
        Health::Problem => Mood::Trouble,
        Health::Done => Mood::Done,
        _ if held(view, unit) => Mood::Queued,
        Health::Working if view.paused || view.execution_queue.contains_key(stage) => Mood::Queued,
        Health::Working => Mood::Working,
        Health::Waiting => Mood::Queued,
        Health::Idle => Mood::Idle,
    }
}

/// The user holds this unit's task back.
fn held(view: &View, unit: &WorkUnit) -> bool {
    unit.task
        .as_deref()
        .and_then(|id| view.task_meta.get(id))
        .is_some_and(|meta| meta.deferred)
}

/// The task row behind a worker's or reviewer's stage.
fn task_of<'a>(view: &'a View, stage: &str) -> Option<&'a TaskRow> {
    let (id, _) = crate::lean::task_role(stage)?;
    view.tasks.iter().find(|task| task.id == id)
}

/// Why a unit in trouble stopped, the most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stop {
    /// Only the user can move it on.
    NeedsUser,
    Failed,
    /// The orchestrator is working out what to do.
    Coordinating,
}

fn stop(view: &View, unit: &WorkUnit) -> Stop {
    unit.stages
        .iter()
        .filter_map(|stage| task_of(view, &stage.id.0))
        .filter_map(stop_of)
        .min()
        // An agent that reports an error before its task does.
        .unwrap_or(Stop::Failed)
}

fn stop_of(task: &TaskRow) -> Option<Stop> {
    match task.status.as_str() {
        status::NEEDS_USER => Some(Stop::NeedsUser),
        status::FAILED => Some(Stop::Failed),
        status::COORDINATING => Some(Stop::Coordinating),
        _ => None,
    }
}

/// What the running agent does, as far as its CLI shows it.
fn doing_pose(view: &View, stage: &str, job: Job) -> Pose {
    match view.doing.get(stage) {
        Some(Doing::Thinking) => Pose::Thinking,
        Some(Doing::Reading) => Pose::Reading,
        Some(Doing::Searching) => Pose::Searching,
        Some(Doing::Editing) => Pose::Typing,
        Some(Doing::Running) => Pose::Watching,
        Some(Doing::Browsing) => Pose::Browsing,
        Some(Doing::Planning) => Pose::Noting,
        Some(Doing::Talking) => Pose::Phoning,
        // Not every CLI shows its tools: the role's usual work then.
        None => match job {
            Job::Manager | Job::Assistant => Pose::Phoning,
            Job::ProjectManager | Job::Architect => Pose::Noting,
            Job::HumanResources | Job::Auditor | Job::Intern => Pose::Reading,
            Job::QualityInspector => Pose::Searching,
            Job::Tester => Pose::Watching,
            _ => Pose::Typing,
        },
    }
}

fn doing_label(doing: Doing) -> &'static str {
    match doing {
        Doing::Thinking => "thinking",
        Doing::Reading => "reading files",
        Doing::Searching => "searching the code",
        Doing::Editing => "editing files",
        Doing::Running => "running a command",
        Doing::Browsing => "browsing the web",
        Doing::Planning => "updating the plan",
        Doing::Talking => "making a call",
    }
}

fn color(rgb: Rgb) -> Color {
    Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn style(ink: Rgb, paper: Rgb) -> Style {
    Style::default().fg(color(ink)).bg(color(paper))
}

/// What the room of a session looks like: the same in every frame, another in
/// another session.
fn room_seed(view: &View) -> u64 {
    let session = view.session_branch.as_deref().or(view.plan.as_deref());
    seed(session.unwrap_or_default())
}

/// The light around one desk, its middle in pixels.
struct Light {
    x: i32,
    y: i32,
    colors: [Rgb; 3],
}

/// One frame of the room.
pub(super) struct Room<'a> {
    graph: &'a Graph,
    view: &'a View,
    theme: &'a Theme,
    tick: u64,
    selected: &'a str,
}

/// Decoration with its top-left cell.
#[derive(Debug, PartialEq, Eq)]
struct Decoration {
    scenes: Vec<(Scene, (i32, i32))>,
    corners: Vec<(Corner, (i32, i32))>,
    /// The row below the desks they pass, and what sets their pace.
    passers: Vec<(Passer, i32, usize)>,
}

impl<'a> Room<'a> {
    pub(super) fn new(
        graph: &'a Graph,
        view: &'a View,
        theme: &'a Theme,
        tick: u64,
        selected: &'a str,
    ) -> Self {
        Self {
            graph,
            view,
            theme,
            tick,
            selected,
        }
    }

    fn desks(&self) -> impl Iterator<Item = (&Node, &WorkUnit)> {
        let expanded = self.graph.expanded.as_deref();
        self.graph
            .nodes
            .iter()
            .filter(move |node| node.visible && expanded != Some(node.key.as_str()))
            .filter_map(|node| Some((node, self.graph.work.for_stage(&node.key)?)))
    }

    /// Draws everything over a canvas that has only the graph's lines, and
    /// perhaps an expanded card, on it.
    pub(super) fn draw(&self, canvas: &mut Canvas) {
        let lights = self.lights();
        let pixels = Pixels::detect(|name| rendering_variable(name)?.into_string().ok());
        self.stage(canvas)
            .show(canvas, |x, y| floor(&lights, x, y), pixels);
    }

    /// Everything in the part of the room that `canvas` shows.
    fn stage(&self, canvas: &Canvas) -> Stage {
        let mut stage = Stage::new(canvas);
        let width = i32::from(self.graph.width) * 2;
        scene::wall(&mut stage, width, i32::from(self.graph.wall), self.tick);
        let seen = |top: i32, rows: i32| {
            let first = i32::from(canvas.origin_y);
            top < first + i32::from(canvas.height) && first < top + rows
        };
        let pixel = |(x, y): (i32, i32)| (x * 2, y * 4);
        let decoration = self.decoration();
        for (passer, row, salt) in decoration.passers {
            if seen(row - 5, 8) {
                passer.draw(&mut stage, row * 4, width, salt, self.tick);
            }
        }
        for (index, (scene, at)) in (0..).zip(decoration.scenes) {
            if seen(at.1, Scene::SIZE.1) {
                // Nobody moves in step with the scene next door.
                scene.draw(&mut stage, pixel(at), self.tick + index * 37);
            }
        }
        for (index, (corner, at)) in (0..).zip(decoration.corners) {
            if seen(at.1, Corner::SIZE.1) {
                corner.draw(&mut stage, pixel(at), self.tick + index * 23);
            }
        }
        for (node, unit) in self.desks() {
            if seen(i32::from(node.y), i32::from(node.height)) {
                self.draw_desk(&mut stage, node, unit);
            }
        }
        stage
    }

    fn lights(&self) -> Vec<Light> {
        let mut lights = Vec::new();
        for (node, unit) in self.desks() {
            let colors = match mood(self.view, unit, &unit.active_stage(self.view).id.0) {
                Mood::Working => colors::WORK_LIGHT,
                Mood::Asking => colors::DECISION_LIGHT,
                Mood::Trouble => colors::TROUBLE_LIGHT,
                _ => continue,
            };
            lights.push(Light {
                x: i32::from(node.x + node.width / 2) * 2,
                y: i32::from(node.y) * 4 + 26,
                colors,
            });
        }
        lights
    }

    /// What stands beside the desks. It is little on purpose: every third
    /// free spot gets something, and few rows have somebody passing.
    fn decoration(&self) -> Decoration {
        let desks: Vec<Rect> = self
            .graph
            .nodes
            .iter()
            .filter(|node| node.visible)
            .map(|node| Rect::new(node.x, node.y, node.width, node.height))
            .collect();
        let floor = (i32::from(self.graph.width), i32::from(self.graph.height));
        let wall = i32::from(self.graph.wall);
        let scenes = free_spots(&desks, floor, wall, Scene::SIZE);
        let corners: Vec<_> = free_spots(&desks, floor, wall, Corner::SIZE)
            .into_iter()
            .filter(|&at| {
                let mut wide = scenes.iter();
                wide.all(|&other| !overlap((at, Corner::SIZE), (other, Scene::SIZE)))
            })
            .collect();
        let seed = room_seed(self.view);
        let mut dice = Dice::new(seed);
        // Three is prime to ten: every scene comes up before one repeats.
        let first = dice.roll(Scene::ALL.len());
        let scenes: Vec<_> = scenes
            .into_iter()
            .step_by(3)
            .enumerate()
            .map(|(index, at)| (Scene::ALL[(first + index * 3) % Scene::ALL.len()], at))
            .collect();
        let first = dice.roll(Corner::ALL.len());
        let corners = corners
            .into_iter()
            .skip(1)
            .step_by(3)
            .enumerate()
            .map(|(index, at)| (Corner::ALL[(first + index) % Corner::ALL.len()], at))
            .collect();
        let mut rows: Vec<i32> = desks.iter().map(|desk| i32::from(desk.bottom())).collect();
        rows.sort_unstable();
        rows.dedup();
        let first = dice.roll(Passer::ALL.len());
        let passers = rows
            .into_iter()
            // Nobody walks through a scene.
            .filter(|row| {
                let mut tops = scenes.iter().map(|(_, (_, top))| top);
                tops.all(|top| row + 3 <= *top || row - 5 >= top + Scene::SIZE.1)
            })
            .step_by(3)
            .enumerate()
            .map(|(index, row)| {
                let passer = Passer::ALL[(first + index) % Passer::ALL.len()];
                (passer, row, dice.roll(1000))
            })
            .collect();
        Decoration {
            scenes,
            corners,
            passers,
        }
    }
}

fn overlap(
    ((ax, ay), (aw, ah)): ((i32, i32), (i32, i32)),
    ((bx, by), (bw, bh)): ((i32, i32), (i32, i32)),
) -> bool {
    ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
}

/// Places of `size` along both edges of the room that no desk comes near,
/// from the top down.
fn free_spots(
    desks: &[Rect],
    (width, height): (i32, i32),
    top: i32,
    size: (i32, i32),
) -> Vec<(i32, i32)> {
    let mut spots = Vec::new();
    for x in [1, width - size.0 - 1] {
        if x < 1 {
            continue;
        }
        let mut y = top;
        while y + size.1 <= height {
            let blocked = desks
                .iter()
                .filter(|desk| {
                    let at = (i32::from(desk.x) - 1, i32::from(desk.y) - 1);
                    let area = (i32::from(desk.width) + 2, i32::from(desk.height) + 2);
                    overlap(((x, y), size), (at, area))
                })
                .map(|desk| i32::from(desk.bottom()) + 1)
                .max();
            match blocked {
                Some(below) => y = below,
                None => {
                    spots.push((x, y));
                    y += size.1 + 1;
                }
            }
        }
    }
    spots.sort_unstable_by_key(|&(x, y)| (y, x));
    spots.dedup();
    spots
}

/// The floor at a pixel: dark tiles, and the light around live desks in
/// three flat steps.
fn floor(lights: &[Light], x: i32, y: i32) -> Rgb {
    const REACH: (i32, i32) = (100, 34);
    let nearest = lights
        .iter()
        .map(|light| {
            let (dx, dy) = (x - light.x, y - light.y);
            let share = |distance: i32, reach: i32| distance * distance * 100 / (reach * reach);
            (share(dx, REACH.0) + share(dy, REACH.1), light)
        })
        .min_by_key(|(distance, _)| *distance);
    match nearest {
        Some((0..42, light)) => light.colors[0],
        Some((42..70, light)) => light.colors[1],
        Some((70..100, light)) => light.colors[2],
        _ if (x.div_euclid(16) + y.div_euclid(16)) % 2 == 0 => colors::FLOOR,
        _ => colors::TILE,
    }
}

#[cfg(test)]
mod tests;
