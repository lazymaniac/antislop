//! The optional "office" look of the graph: a software company in the evening.
//! Every work unit has a room in the building, and what goes on in it is what
//! its agent does: the work on the screens, the checks on the board, what is
//! said. Dependencies run from floor to floor through pneumatic tubes.
//!
//! `building` is the layout in cells, `brief` and `talk` turn the view into
//! facts and words, `rooms` and `site` paint, and `stage` makes cells of it.

use super::*;
use crate::lean::tasks::status;
use crate::lean::tui::view::{
    Moment, Stage as Phase, TaskRow, change_words, clean_line, status_label,
};
use crate::lean::tui::work_units::WorkUnit;
use crate::lean::{native::Doing, task_role};

mod art;
mod brief;
mod building;
mod cast;
mod colors;
mod facade;
mod jobs;
mod octants;
mod people;
mod pixmap;
mod portrait;
mod props;
mod rooms;
mod screen;
mod screens;
mod site;
mod sky;
mod stage;
mod story;
mod talk;
mod tubes;

use art::Paint;
pub(in crate::lean::tui) use brief::Attention;
use brief::{Brief, score};
pub(super) use building::{
    Building, CLOSED_HEIGHT, MAX_ROOM, MIN_ROOM, ROOM_HEIGHT, SHAFT, WALL, assign_slots, is_closed,
    roof_rows, rooms_across,
};
use building::{Floor, strip};
use pixmap::{CELL_H, CELL_W, Pixels, Rgb};
use rooms::{Picture, Scene, State, Suite};
use screens::Act;
use sky::Sky;
use stage::{Bubble, Stage};

pub(in crate::lean::tui) use portrait::{RECEPTIONIST, Resident, receptionist, resident};
#[cfg(test)]
pub(in crate::lean::tui) use screen::evening;
pub(in crate::lean::tui) use screen::{Scenery, frame_dialog};
pub(in crate::lean::tui) use story::Tale;

/// The column of a room where the tubes of its dependencies meet it, clear of
/// the people below and of what they say.
pub(super) const PORT_X: u16 = 25;
/// Viewports a room with its walls needs; smaller ones keep the classic cards.
const MIN_VIEWPORT: (u16, u16) = (MIN_ROOM + 2 * WALL, 14);

/// Whether pictures show the finest pixels or those that every font has.
pub(in crate::lean::tui) fn draws_fine_pixels(theme: &Theme) -> bool {
    Pixels::of(theme) == Pixels::Octant
}

pub(super) fn fits(viewport: Option<(u16, u16)>) -> bool {
    viewport.is_none_or(|(width, height)| width >= MIN_VIEWPORT.0 && height >= MIN_VIEWPORT.1)
}

fn seed(key: &str) -> u64 {
    // FNV-1a: neighbouring task ids must not look alike.
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    }) >> 8
}

/// The columns for words above a room `width` columns wide.
fn speech_columns(width: u16) -> usize {
    usize::from(width.saturating_sub(4))
}

/// The most rows that whoever works on `unit` fills with words above a room
/// `width` columns wide, once it is in focus.
pub(super) fn speech_rows(view: &View, unit: &WorkUnit, width: u16) -> u16 {
    let brief = Brief::new(view, unit);
    let pages = story::pages(&brief);
    // The number of the page stands below the words.
    let foot = usize::from(!pages.is_empty());
    let now = talk::lines(&brief);
    let rows = pages.iter().chain(&now).map(|speech| {
        let columns = talk::columns(speech, speech_columns(width));
        talk::rows(speech, columns, talk::TALL - foot).len()
    });
    (rows.max().unwrap_or(0) + foot) as u16
}

/// The story that whoever works on `unit` tells once it is in focus.
pub(in crate::lean::tui) fn tale(view: &View, unit: &WorkUnit) -> Tale {
    Tale::new(&Brief::new(view, unit))
}

/// What `unit` asks of the user right now.
pub(in crate::lean::tui) fn attention(view: &View, unit: &WorkUnit) -> Attention {
    Brief::new(view, unit).attention()
}

/// Whether nothing goes on in the room of `unit`, so that it may be closed.
/// `None` for one that never is.
pub(super) fn rests(view: &View, unit: &WorkUnit) -> Option<bool> {
    Brief::new(view, unit).rests()
}

/// The words of the title row of a room.
struct Caption {
    sign: String,
    title: String,
    aside: String,
    /// The aside is what the user can do.
    actionable: bool,
}

impl Caption {
    fn new(node: &Node, brief: &Brief<'_>, theme: &Theme) -> Self {
        let width = usize::from(node.width) - 2;
        let action = brief.action();
        let actionable = action.is_some();
        // What to do stays whole, at the title's expense. A closed room may
        // name another task here.
        let share = match actionable {
            true => width * 2 / 3,
            false if is_closed(node.height) => width * 2 / 5,
            false => width / 3,
        };
        let aside = action.unwrap_or_else(|| {
            if is_closed(node.height) {
                brief.outcome(theme)
            } else {
                brief.result()
            }
        });
        let aside = theme.fit(&aside, share);
        let (sign, _) = brief.standing(theme);
        let room = width.saturating_sub(sign.width() + 1 + aside.width() + 2);
        Self {
            title: theme.fit(&clean(&brief.unit.title), room),
            sign,
            aside,
            actionable,
        }
    }
}

/// Whether the room of `unit` has place for all of `title`.
pub(in crate::lean::tui) fn names(
    graph: &Graph,
    view: &View,
    unit: &WorkUnit,
    title: &str,
    theme: &Theme,
) -> bool {
    let mut nodes = graph.nodes.iter().filter(|_| graph.office);
    let room = nodes.find(|node| node.visible && node.key == unit.card);
    room.is_some_and(|node| {
        Caption::new(node, &Brief::new(view, unit), theme).title == clean(title)
    })
}

/// Words about something of this attention outside of the rooms: a lit sign
/// where the user is needed, as on the rooms themselves.
pub(in crate::lean::tui) fn sign_style(attention: Attention) -> Style {
    let signal = color(colors::signal(attention));
    if attention.calls() {
        Style::new()
            .fg(color(colors::NIGHT))
            .bg(signal)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(signal)
    }
}

/// The task row behind a worker's or reviewer's stage.
fn task_of<'a>(view: &'a View, stage: &str) -> Option<&'a TaskRow> {
    let (id, _) = task_role(stage)?;
    view.task_by_id(id)
}

fn color(rgb: Rgb) -> Color {
    Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// The pixels of a picture that a room `width` columns wide has place for.
fn shown(width: u16) -> i32 {
    (i32::from(width) * 2).min(rooms::WIDTH)
}

fn style(ink: Rgb, paper: Rgb) -> Style {
    Style::default().fg(color(ink)).bg(color(paper))
}

/// A sign on two wires from the ceiling, with a space around every word.
fn hang_sign<'w>(
    stage: &mut Stage,
    sign: Rect,
    words: impl Iterator<Item = (&'w str, Rgb)>,
    frame: Rgb,
) {
    let (x, y) = (i32::from(sign.x) * 2, i32::from(sign.y) * 4);
    let wide = i32::from(sign.width) * 2;
    for wire in [x + 4, x + wide - 5] {
        stage.art.rect(wire, y - 4, 1, 3, frame);
    }
    stage.art.rect(x - 1, y - 1, wide + 2, 6, frame);
    stage.art.rect(x, y, wide, 4, colors::NIGHT);
    let mut at = sign.x;
    for (word, ink) in words {
        stage.write((at, sign.y), format!(" {word}"), style(ink, colors::NIGHT));
        at += word.width() as u16 + 1;
    }
    stage.write((at, sign.y), " ", style(colors::PAPER, colors::NIGHT));
}

/// What the building of a session looks like: the same in every frame,
/// another in another session.
fn house_seed(view: &View) -> u64 {
    let session = view.session_branch.as_deref().or(view.plan.as_deref());
    seed(session.unwrap_or_default())
}

/// The evening of a session over `width` by `height` cells.
fn sky_over(view: &View, (width, height): (u16, u16), tick: u64) -> Sky {
    Sky {
        width: i32::from(width) * CELL_W as i32,
        height: i32::from(height) * CELL_H as i32,
        tick: small(tick),
        seed: (house_seed(view) & 0xffff) as i32,
    }
}

/// The tick as the pictures count it.
fn small(tick: u64) -> i32 {
    (tick % 10_000_000) as i32
}

/// A painted room and the step of the animation it shows.
struct Painted {
    scene: Scene,
    step: i32,
    picture: std::rc::Rc<Picture>,
    used: bool,
}

thread_local! {
    /// The rooms of the last frame. A picture costs far more to paint than to
    /// copy, and most of them do not change from one frame to the next.
    static PAINTED: std::cell::RefCell<HashMap<String, Painted>> = Default::default();
}

/// The room `name` at `tick`. Where nobody works things move at half the pace.
fn picture(name: String, scene: Scene, tick: i32) -> std::rc::Rc<Picture> {
    let live = scene.state.is_live() && !scene.is_closed();
    let pace = if live || scene.state == State::Failed || scene.moment.is_some() {
        2
    } else {
        4
    };
    let step = (tick + scene.seed % pace) / pace;
    PAINTED.with_borrow_mut(|painted| {
        if let Some(known) = painted.get_mut(&name)
            && known.step == step
            && known.scene == scene
        {
            known.used = true;
            return known.picture.clone();
        }
        let picture = std::rc::Rc::new(scene.paint(step * pace));
        let room = Painted {
            scene,
            step,
            picture: picture.clone(),
            used: true,
        };
        painted.insert(name, room);
        picture
    })
}

/// Forgets the rooms that were not on screen since the last call.
fn forget_unseen_rooms() {
    PAINTED.with_borrow_mut(|painted| {
        painted.retain(|_, room| std::mem::take(&mut room.used));
    });
}

/// One frame of the building.
pub(in crate::lean::tui) struct Room<'a> {
    graph: &'a Graph,
    view: &'a View,
    theme: &'a Theme,
    tick: u64,
    selected: &'a str,
    /// The page of the story that is on in the room in focus.
    page: Option<usize>,
}

impl<'a> Room<'a> {
    pub(in crate::lean::tui) fn new(
        graph: &'a Graph,
        view: &'a View,
        theme: &'a Theme,
        tick: u64,
        focus: InFocus<'a>,
    ) -> Self {
        Self {
            graph,
            view,
            theme,
            tick,
            selected: focus.card,
            page: focus.page,
        }
    }

    fn tick(&self) -> i32 {
        small(self.tick)
    }

    fn occupied(&self) -> impl Iterator<Item = (&'a Node, &'a WorkUnit)> {
        let expanded = self.graph.expanded.as_deref();
        self.graph
            .nodes
            .iter()
            .filter(move |node| node.visible && expanded != Some(node.key.as_str()))
            .filter_map(|node| Some((node, self.graph.work.for_stage(&node.key)?)))
    }

    /// Draws everything over a canvas that is empty but for an expanded card.
    pub(super) fn draw(&self, canvas: &mut Canvas, relations: Relations) {
        let pixels = Pixels::of(self.theme);
        self.stage(canvas, relations).show(canvas, pixels);
    }

    /// The town with the building in it, for a viewport `rows` rows high.
    fn site(&self, rows: u16) -> site::Site<'a> {
        // The sky goes on below a graph that ends above the viewport.
        let size = (self.graph.width, self.graph.height.max(rows));
        let sky = sky_over(self.view, size, self.tick);
        let mut site = site::Site::new(&self.graph.building, sky);
        site.score = score(self.view);
        site.party = self.view.stage() == Phase::Done;
        site
    }

    /// Everything in the part of the building that `canvas` shows.
    fn stage(&self, canvas: &Canvas, relations: Relations) -> Stage {
        let mut stage = Stage::new(canvas);
        let seed = house_seed(self.view);
        let site = self.site(canvas.height);
        let party = site.party;
        site.paint(&mut stage.art);
        let briefs: Vec<_> = self
            .occupied()
            .map(|(node, unit)| (node, Brief::new(self.view, unit)))
            .collect();
        // Rooms step back only behind others where something goes on.
        let busy = briefs
            .iter()
            .any(|(_, brief)| !brief.attention().is_quiet());
        let busy = busy && !party;
        self.shared_rooms(&mut stage, seed as usize, busy);

        let steps_back = |node: &Node, brief: &Brief<'_>| {
            let rests = brief.attention().is_quiet() && brief.moment.is_none();
            busy && rests && node.key != self.selected
        };
        let tenants = jobs::tenants(self.view, &self.graph.work.units, seed as usize % 10);
        let most_awaited = self.view.most_awaited();
        let mut states = HashMap::new();
        let mut speakers = Vec::new();
        for (node, brief) in &briefs {
            states.insert(node.key.as_str(), brief.state);
            if !stage.shows(node.y, node.height) {
                continue;
            }
            let Some(&(suite, look)) = tenants.get(brief.unit.card.as_str()) else {
                continue;
            };
            let quiet = steps_back(node, brief);
            let scene = Scene {
                suite,
                state: brief.scenery(),
                act: brief.act,
                agent: look,
                board: brief.board(),
                seed: (crate::lean::tui::graph::office::seed(&node.key) & 0xffff) as i32,
                width: shown(node.width),
                height: i32::from(node.height - strip(node.height)) * 4,
                sign: match self.sign(brief) {
                    Some((_, width)) if is_closed(node.height) => i32::from(width) * 2 + 6,
                    _ => 0,
                },
                quiet,
                drowsy: brief.dozes(),
                queue: brief.queue(most_awaited) as i32,
                festive: party,
                moment: brief
                    .moment
                    .map(|(moment, ago)| (moment, (ago / 200 * 2) as i32)),
            };
            let picture = picture(node.key.clone(), scene, self.tick());
            let head = self.hang(&mut stage, &picture, (node.x, node.y, node.width));
            let front = colors::front(brief.attention(), quiet, picture.floor);
            self.floor(&mut stage, node, front, quiet);
            self.title(&mut stage, node, brief, front);
            if !is_closed(node.height) {
                self.crew(&mut stage, node, brief, front);
            }
            speakers.push((*node, brief, head));
        }
        self.tubes(&mut stage, relations, &states);
        // Who matters most speaks first and gets the room to do so.
        speakers.sort_by_key(|(node, brief, _)| {
            (node.key != self.selected, !brief.attention().calls())
        });
        for (node, brief, head) in &speakers {
            let selected = node.key == self.selected;
            if selected {
                self.focus(&mut stage.art, node);
            }
            // Only a long story of the room in focus may cover the floor of
            // another one, and never of one that needs the user.
            let kept = speakers
                .iter()
                .filter(|(_, other, _)| !selected || other.attention().calls())
                .map(|(other, ..)| {
                    let rows = strip(other.height);
                    let top = other.y + other.height - rows;
                    Rect::new(other.x, top, other.width, rows)
                });
            self.say(&mut stage, node, (brief, *head), kept);
        }
        for (node, brief, _) in &speakers {
            let quiet = steps_back(node, brief);
            self.changes(&mut stage, node, brief, quiet);
            self.queue(&mut stage, node, brief.queue(most_awaited));
        }
        forget_unseen_rooms();
        stage
    }

    /// Puts a room into the building, cut to `width` columns, and returns the
    /// pixel column of the agent's head.
    fn hang(&self, stage: &mut Stage, picture: &Picture, (x, y, width): (u16, u16, u16)) -> i32 {
        let (left, top) = (i32::from(x) * 2, i32::from(y) * 4);
        let shown = shown(width);
        stage
            .art
            .copy(&picture.art, picture.cut, (left, top), shown);
        for wall in [left - 1, left + shown] {
            stage.art.rect(wall, top, 1, picture.art.height(), 0x0e1224);
        }
        left + picture.agent - picture.cut
    }

    /// The rooms that belong to nobody: where people eat, meet and play.
    fn shared_rooms(&self, stage: &mut Stage, seed: usize, quiet: bool) {
        const SUITES: [Suite; 4] = [Suite::Canteen, Suite::PingPong, Suite::Standup, Suite::Copy];
        let building = &self.graph.building;
        let mut next = seed % SUITES.len();
        for floor in &building.floors {
            for &slot in &floor.vacant {
                let lobby = !floor.captioned && slot == 0;
                let suite = if lobby {
                    Suite::Reception
                } else {
                    next += 1;
                    SUITES[next % SUITES.len()]
                };
                if stage.shows(floor.y, floor.height) {
                    self.shared_room(stage, (floor, slot), suite, quiet);
                }
            }
        }
    }

    fn shared_room(
        &self,
        stage: &mut Stage,
        (floor, slot): (&Floor, u16),
        suite: Suite,
        quiet: bool,
    ) {
        let building = &self.graph.building;
        let scene = Scene {
            suite,
            state: State::Shared,
            act: Act::Plan,
            agent: &cast::LEAD,
            board: props::Board {
                tasks: score(self.view),
                ..Default::default()
            },
            seed: i32::from(floor.y) * 7 + i32::from(slot) * 31,
            width: shown(building.room),
            height: i32::from(floor.height) * 4,
            sign: 0,
            quiet,
            drowsy: false,
            queue: 0,
            festive: false,
            moment: None,
        };
        let name = format!("floor:{}:{slot}", floor.y);
        let picture = picture(name, scene, self.tick());
        let at = (building.column(slot), floor.y, building.room);
        self.hang(stage, &picture, at);
    }

    /// The front of the floor a room stands on, between the same walls and of
    /// the same material. Its edge catches the light of the room.
    fn floor(&self, stage: &mut Stage, node: &Node, front: colors::Front, quiet: bool) {
        const JOINT: i32 = 24;
        let (left, width) = (i32::from(node.x) * 2, i32::from(node.width) * 2);
        let rows = strip(node.height);
        let top = i32::from(node.y + node.height - rows) * 4;
        let height = i32::from(rows) * 4;
        let art = &mut stage.art;
        art.rect(left - 1, top, width + 2, height, 0x0e1224);
        art.rect(left, top, width, height, front.paper);
        let edge = colors::edge(front, quiet);
        art.rect(left, top - 1, width, 1, edge);
        let joint = art::shaded(front.paper, front.joints);
        for x in (left + JOINT..left + width).step_by(JOINT as usize) {
            art.rect(x, top, 1, height, joint);
        }
    }

    /// How much the writer of the room changed, and the columns that takes.
    fn sign(&self, brief: &Brief<'_>) -> Option<([String; 3], u16)> {
        let words = change_words(self.view.change_stat(brief.task?)?);
        let width = words.iter().map(|word| word.width() + 1).sum::<usize>() + 1;
        Some((words, width as u16))
    }

    /// The sign that hangs from the ceiling of a writer: how much it changed.
    fn changes(&self, stage: &mut Stage, node: &Node, brief: &Brief<'_>, quiet: bool) {
        let Some((words, width)) = self.sign(brief) else {
            return;
        };
        let right = node.right().saturating_sub(2);
        let sign = Rect::new(right.saturating_sub(width), node.y + 1, width, 1);
        if sign.x <= node.x || stage.is_said_over(sign) {
            return;
        }
        let dimmed = |color| {
            if quiet {
                art::mix(color, colors::NIGHT, 0.5)
            } else {
                color
            }
        };
        let inks = [colors::PAPER, colors::ADDED, colors::REMOVED].map(dimmed);
        let words = words.iter().map(String::as_str).zip(inks);
        hang_sign(stage, sign, words, dimmed(props::DARK_STEEL));
    }

    /// The sign over the people who wait in front of a room.
    fn queue(&self, stage: &mut Stage, node: &Node, waiting: usize) {
        if waiting == 0 || is_closed(node.height) {
            return;
        }
        let words = format!("{waiting} wait for this");
        let sign = Rect::new(node.x + 2, node.y + 1, words.width() as u16 + 2, 1);
        if !stage.is_said_over(sign) {
            let words = [(words.as_str(), colors::UNUSUAL)];
            hang_sign(stage, sign, words.into_iter(), props::DARK_STEEL);
        }
    }

    /// The upper row on the front of the floor: how the task stands, its title
    /// and what came of it, or what the user can do about it.
    fn title(&self, stage: &mut Stage, node: &Node, brief: &Brief<'_>, front: colors::Front) {
        let selected = node.key == self.selected;
        let (left, row) = (node.x + 1, node.y + node.height - strip(node.height));
        let width = usize::from(node.width) - 2;
        let ink = |color: Rgb, bold: bool| {
            let bold = if bold {
                Modifier::BOLD
            } else {
                Modifier::empty()
            };
            style(color, front.paper).add_modifier(bold)
        };
        // A mark beside the title, for whoever cannot see the frame.
        if selected {
            let pointer = self.theme.glyphs().pointer;
            stage.write((node.x, row), pointer, ink(front.title, true));
        }
        let Caption {
            sign,
            title,
            aside,
            actionable,
        } = Caption::new(node, brief, self.theme);
        let indent = sign.width() + 1;
        let loud = selected || !brief.attention().is_quiet();
        stage.write((left, row), sign, ink(front.state, true));
        stage.write((left + indent as u16, row), title, ink(front.title, loud));
        let at = left + width.saturating_sub(aside.width()) as u16;
        let color = if actionable { front.state } else { front.dim };
        stage.write((at, row), aside, ink(color, actionable));
    }

    /// The lower row: who is on it, what they do, and in which round and for
    /// how long.
    fn crew(&self, stage: &mut Stage, node: &Node, brief: &Brief<'_>, front: colors::Front) {
        const INDENT: u16 = 2;
        let (left, row) = (
            node.x + 1 + INDENT,
            node.y + node.height - strip(node.height) + 1,
        );
        let width = usize::from(node.width - 2 - INDENT);
        let ink = |color: Rgb| style(color, front.paper);
        let (_, state) = brief.standing(self.theme);
        let role = brief.job.title();
        // The state stays whole, at the expense of what was before.
        let room = width.saturating_sub(role.width() + 3 + state.width() + 2);
        let mut history = brief.history();
        // The clock counts the agent's work: it stands still while the checks
        // of a project run.
        let checked = brief.task.is_some_and(|task| task.check.is_some());
        if brief.attention().at_work() && !checked {
            let worked = brief.unit.elapsed_ms(self.view);
            let clock = super::super::flow_editor::format_clock_mm_ss(worked);
            let dot = if history.is_empty() { "" } else { " · " };
            let clocked = format!("{history}{dot}{clock}");
            if clocked.width() <= room {
                history = clocked;
            }
        }
        let history = self.theme.fit(&history, room);
        let state = self.theme.fit(&format!(" · {state}"), width - role.width());
        let after = left + role.width() as u16;
        stage.write((left, row), role, ink(front.dim));
        let quiet = brief.quiet_minutes().is_some();
        let color = if quiet { colors::UNUSUAL } else { front.state };
        stage.write((after, row), state, ink(color));
        let at = left + width.saturating_sub(history.width()) as u16;
        stage.write((at, row), history, ink(front.dim));
    }

    fn tubes(&self, stage: &mut Stage, relations: Relations, states: &HashMap<&str, State>) {
        let nodes = self
            .graph
            .nodes
            .iter()
            .map(|node| (node.key.as_str(), node))
            .collect();
        let shown: Vec<_> = self
            .graph
            .edges
            .iter()
            .filter(|edge| relations.shows(edge, Some(self.selected)))
            .filter_map(|edge| Some((edge, self.graph.edge_path(edge, &nodes)?)))
            .collect();
        tubes::paint(
            &mut stage.art,
            self.graph,
            &shown,
            states,
            self.selected,
            self.tick(),
        );
        for (edge, path) in &shown {
            let (Some(label), Some(at)) = (&edge.label, self.graph.label_cell(edge, path)) else {
                continue;
            };
            let glass = match edge.kind {
                Kind::Mail { .. } => colors::MAIL_TUBE.glass,
                _ => colors::REVIEW_TUBE.glass,
            };
            stage.write(at, label.as_str(), style(glass, colors::NIGHT));
        }
    }

    /// The corners of a frame around the room in focus. They breathe, and
    /// they leave the picture alone.
    fn focus(&self, art: &mut art::Art, node: &Node) {
        const BREATH: [i32; 8] = [2, 2, 3, 3, 4, 3, 3, 2];
        const LENGTH: i32 = 11;
        let out = BREATH[(self.tick as usize / 2) % BREATH.len()];
        let (left, top) = (i32::from(node.x) * 2 - out, i32::from(node.y) * 4 - out);
        let right = i32::from(node.right()) * 2 + out;
        let bottom = i32::from(node.y + node.height) * 4 + out;
        for (edge, color) in [(1, colors::NIGHT), (0, colors::FOCUS)] {
            for x in [left, right - LENGTH] {
                for y in [top, bottom - 2] {
                    art.rect(x - edge, y - edge, LENGTH + 2 * edge, 2 + 2 * edge, color);
                }
            }
            for x in [left, right - 2] {
                for y in [top, bottom - LENGTH + 2] {
                    let height = LENGTH - 2 + 2 * edge;
                    art.rect(x - edge, y - edge, 2 + 2 * edge, height, color);
                }
            }
        }
    }

    /// What whoever is in focus says: the page of their story that is on, or
    /// what happens now, with the foot of the page.
    fn told(&self, brief: &Brief<'_>) -> (Vec<String>, String) {
        let mut pages = match self.page {
            Some(_) => story::pages(brief),
            None => Vec::new(),
        };
        let now = pages.len();
        let page = self.page.unwrap_or(0).min(now);
        let foot = match now {
            0 => String::new(),
            _ => story::foot(page, now + 1),
        };
        if page < now {
            (pages.swap_remove(page), foot)
        } else {
            (talk::speech(brief, self.tick), foot)
        }
    }

    /// Whoever needs the user, or is in focus, keeps talking; the others take
    /// turns, so that the building is lively and still readable. What was
    /// asked for gets the most room: who is in focus tells the whole story.
    fn say(
        &self,
        stage: &mut Stage,
        node: &Node,
        (brief, head): (&Brief<'_>, i32),
        kept: impl Iterator<Item = Rect>,
    ) {
        /// Ticks of one round of talk, and how long a line stays in it.
        const ROUND: u64 = 480;
        const STAYS: u64 = 160;
        /// Rows of a bubble on the wall of the room itself.
        const INSIDE: usize = 4;
        let turn = (self.tick + seed(&node.key) % ROUND) % ROUND;
        let selected = node.key == self.selected;
        let urgent = brief.attention().calls();
        let works = brief.attention().at_work();
        let excited = brief.moment.is_some();
        // Nobody is heard through closed windows.
        if is_closed(node.height) || !(selected || urgent || excited || works && turn < STAYS) {
            return;
        }
        let (speech, foot) = if selected {
            self.told(brief)
        } else {
            (talk::overheard(brief, self.tick), String::new())
        };
        let rows = |columns, most: usize| {
            // A foot without words above it says nothing.
            let foot = usize::from(!foot.is_empty() && most > 2);
            talk::rows(&speech, columns, most - foot)
        };
        let most = match (selected, urgent) {
            (true, _) => talk::TALL,
            (_, true) => 5,
            _ => talk::SMALL,
        };
        let wide = talk::columns(&speech, speech_columns(node.width));
        let small = talk::COLUMNS.min(wide);
        let floor = Rect::new(node.x, node.y, node.width, 1);
        let above = usize::from(stage.free_above(floor, kept)).min(most);
        let inside = INSIDE.min(most);
        // Above the room, or on its back wall where that has more to give.
        let mut places = [(wide, above, true), (small, inside, false)];
        if above < rows(wide, most).len() && above * wide < inside * small {
            places.swap(0, 1);
        }
        let top = i32::from(node.y);
        let spoken = if selected || urgent || excited {
            usize::MAX
        } else {
            turn as usize * 3
        };
        for (columns, most, above) in places {
            if most == 0 {
                continue;
            }
            let rows = rows(columns, most);
            let foot = if most > 2 && foot.width() <= columns {
                foot.clone()
            } else {
                String::new()
            };
            let words = rows.iter().chain([&foot]).map(|row| row.width());
            let widest = words.max().unwrap_or(0) as i32 + 2;
            let last = i32::from(node.right()) - widest - 1;
            let x = ((head + 14) / 2 + 1).min(last).max(i32::from(node.x) + 1);
            let y = if above {
                top - rows.len() as i32 - i32::from(!foot.is_empty())
            } else {
                top + 1
            };
            let bubble = Bubble {
                at: (x, y),
                mouth: head + 9,
                rows,
                foot,
                colors: colors::bubble(brief.attention(), selected),
                spoken,
            };
            if stage.bubble(bubble) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests;
