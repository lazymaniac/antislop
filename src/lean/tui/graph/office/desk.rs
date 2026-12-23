//! One workstation: the person, what stands on the desk, and on the desk's
//! front what the user needs to know.

use super::colors::{self, Desk, FLOOR, NIGHT, TEXT, calm, mix};
use super::furniture;
use super::gadgets::{self, Gadget};
use super::pixmap::Pixmap;
use super::scene::Dice;
use super::stage::Stage;
use super::*;

/// Where people stop and things begin, in pixels from the desk's left edge.
const GADGETS_X: i32 = 56;
/// Rows of the front: the state, then the title.
const FRONT: i32 = 12;
/// Columns of a bubble's text.
pub(super) const BUBBLE_COLUMNS: usize = 28;
/// Columns of text a bubble has on a desk `width` columns wide: it starts
/// beside the head and ends, padding included, on its own desk.
pub(super) fn bubble_columns(width: u16) -> usize {
    usize::from(width)
        .saturating_sub(BUBBLE_X as usize + 2)
        .min(BUBBLE_COLUMNS)
}

/// Pixels an empty desk leaves out: nobody's head is there.
const EMPTY_DESK_SKIP: i32 = 12;

fn look(mood: Mood) -> Desk {
    match mood {
        Mood::Asking => colors::NEEDS_ME_DESK,
        Mood::Trouble => colors::FAILED_DESK,
        Mood::Working => colors::WORKING_DESK,
        Mood::Queued | Mood::Idle => colors::WAITING_DESK,
        Mood::Done => colors::DONE_DESK,
    }
}

/// What somebody does at the desk. Whoever waits passes the time.
fn pose(view: &View, stage: &str, job: Job, mood: Mood, seed: u64, tick: u64) -> Pose {
    match mood {
        Mood::Working => doing_pose(view, stage, job),
        Mood::Asking => Pose::HandUp,
        Mood::Trouble if (tick / 40).is_multiple_of(2) => Pose::Panicking,
        Mood::Trouble => Pose::Yelling,
        Mood::Queued => match (seed + tick / 150) % 3 {
            0 => Pose::Sipping,
            1 => Pose::Video,
            _ => Pose::Thinking,
        },
        Mood::Idle | Mood::Done => match (seed / 3 + (tick + seed % 200) / 200) % 4 {
            0 => Pose::Sleeping,
            1 => Pose::Laughing,
            2 => Pose::Video,
            _ => Pose::Sipping,
        },
    }
}

/// How far what stands on a desk steps back, in percent.
fn fade(mood: Mood) -> u32 {
    match mood {
        Mood::Working | Mood::Asking | Mood::Trouble => 0,
        Mood::Queued | Mood::Idle => 6,
        Mood::Done => 12,
    }
}

impl Room<'_> {
    pub(super) fn draw_desk(&self, stage: &mut Stage, node: &Node, unit: &WorkUnit) {
        let key = unit.active_stage(self.view).id.0.as_str();
        let mood = mood(self.view, unit, key);
        let job = job(self.view, key);
        let seed = seed(&node.key);
        let pose = if node.collapsed {
            Pose::Away
        } else {
            pose(self.view, key, job, mood, seed, self.tick)
        };
        let person = Person {
            job,
            mood,
            pose,
            seed,
            // Whoever has nothing to do is not in a hurry either.
            frame: if mood.is_live() {
                self.tick / TICKS_PER_FRAME
            } else {
                self.tick / (2 * TICKS_PER_FRAME) + seed % 7
            },
        };
        let desk = look(mood);
        self.draw_desktop(stage, node, unit, &person);
        let front = self.draw_front(stage, node, &desk, mood);
        let selected = node.key == self.selected;
        if selected {
            let (left, width) = (i32::from(node.x) * 2, i32::from(node.width) * 2);
            stage.paint((left, front - 4), &[(0, 1, width, 1, TEXT)]);
            // The sides end with the desk: nothing below it can be cut off
            // by the viewport. They go behind the lines, so an arrow beside
            // the desk stays visible.
            stage.behind(
                (left, front - 4),
                &[(-2, 1, 2, 12, TEXT), (width, 1, 2, 12, TEXT)],
            );
        }
        let row = i32::from(node.y) + (front + 1 - i32::from(node.y) * 4) / 4;
        self.write_front(stage, (node, row), unit, key, &person, &desk);
        if mood.is_live() && !node.collapsed {
            self.say(stage, node, &person);
        }
    }

    /// The person and their things.
    fn draw_desktop(&self, stage: &mut Stage, node: &Node, unit: &WorkUnit, person: &Person) {
        let mut picture = Pixmap::new(usize::from(node.width), usize::from(DESK_HEIGHT));
        let p = &mut picture;
        let live = person.mood.is_live();
        let away = person.pose == Pose::Away;
        furniture::chair(p, away);
        if !away {
            people::seated(p, person.job, person.pose, person.seed, person.frame);
        } else if person.seed.is_multiple_of(4) {
            let coat = gadgets::coat(person.seed / 5);
            gadgets::sleeping_cat(p, (17, furniture::DESK + 1), coat, self.tick / 4);
        }
        let lamp = match person.mood {
            Mood::Working if (self.tick / 6).is_multiple_of(2) => colors::WORKING,
            Mood::Working => 0x4c8a76,
            Mood::Asking => colors::NEEDS_ME,
            Mood::Trouble => colors::FAILED,
            Mood::Queued | Mood::Idle | Mood::Done => 0x365058,
        };
        furniture::monitor(p, lamp, live);
        let comments = unit
            .stages
            .iter()
            .flat_map(|stage| self.view.comments_on(&stage.id.0))
            .filter(|comment| comment.status == "open")
            .count();
        furniture::notes(p, comments);
        for (gadget, x) in things(person.seed, i32::from(node.width) * 2, live) {
            gadget.draw(p, (x, furniture::DESK), person.frame, live);
        }
        let task = unit.task.as_deref();
        let round = task
            .and_then(|id| self.view.tasks.iter().find(|task| task.id == id))
            .map_or(0, |task| task.round);
        furniture::mugs(p, round.min(2));
        furniture::keepsake(p, person.job, person.seed);
        furniture::emote(p, person.pose, person.frame);

        let skip = if away { EMPTY_DESK_SKIP } else { 0 };
        let (left, top) = (i32::from(node.x) * 2, i32::from(node.y) * 4 - skip);
        let fade = fade(person.mood);
        for y in skip..furniture::DESK {
            for x in 0..i32::from(node.width) * 2 {
                if let Some(color) = picture.get(x as usize, y as usize) {
                    let color = if live {
                        color
                    } else {
                        mix(calm(color), FLOOR, fade)
                    };
                    stage.pixel(left + x, top + y, color);
                }
            }
        }
    }

    /// The desk itself. Returns the pixel row where its front begins.
    fn draw_front(&self, stage: &mut Stage, node: &Node, desk: &Desk, mood: Mood) -> i32 {
        let width = i32::from(node.width) * 2;
        let bottom = (i32::from(node.y) + i32::from(node.height)) * 4;
        // It flashes, slowly, until somebody answers.
        let top = if mood == Mood::Asking && self.tick / 5 % 2 == 1 {
            desk.front
        } else {
            desk.top
        };
        let side = mix(desk.front, NIGHT, 35);
        stage.paint(
            (i32::from(node.x) * 2, bottom - FRONT),
            &[
                (0, 0, width, 2, top),
                (0, 2, width, 1, mix(desk.top, desk.front, 45)),
                (0, 3, width, 9, desk.front),
                (0, 3, 2, 9, side),
                (width - 2, 3, 2, 9, side),
            ],
        );
        // The shadow falls on the row below, where a link may enter the desk.
        stage.behind(
            (i32::from(node.x) * 2, bottom),
            &[(2, 0, width - 4, 1, NIGHT)],
        );
        bottom - FRONT + 3
    }

    fn write_front(
        &self,
        stage: &mut Stage,
        (node, row): (&Node, i32),
        unit: &WorkUnit,
        key: &str,
        person: &Person,
        desk: &Desk,
    ) {
        let (view, theme) = (self.view, self.theme);
        let selected = node.key == self.selected;
        let live = person.mood.is_live();
        let left = i32::from(node.x) + 1;
        let width = usize::from(node.width) - 2;
        let right = |text: &str| left + width.saturating_sub(text.width()) as i32;

        let plate = format!(" {} ", person.job.title());
        let (ink, paper) = if selected { (FLOOR, TEXT) } else { desk.plate };
        let bold = |style: Style, bold| {
            if bold {
                style.add_modifier(Modifier::BOLD)
            } else {
                style
            }
        };
        stage.write((left, row), plate.as_str(), bold(style(ink, paper), true));

        let clock = super::super::super::flow_editor::format_clock_mm_ss(unit.elapsed_ms(view));
        let room = width.saturating_sub(plate.width() + clock.width() + 3);
        let state = theme.fit(&self.state(unit, key, person.mood), room);
        let at = left + 1 + plate.width() as i32;
        stage.write((at, row), state, bold(style(desk.state, desk.front), live));
        stage.write(
            (right(&clock), row),
            clock.as_str(),
            style(desk.dim, desk.front),
        );

        let aside = theme.fit(&self.aside(unit, key, person.mood), width / 2);
        let title = clean(&unit.title);
        let title = theme.fit(&title, width.saturating_sub(aside.width() + 2));
        let ink = style(desk.text, desk.front);
        stage.write((left, row + 1), title, bold(ink, live || selected));
        let ink = style(desk.dim, desk.front);
        stage.write((right(&aside), row + 1), aside.as_str(), ink);
    }

    /// The state in a sign and in words, so it never depends on color alone.
    fn state(&self, unit: &WorkUnit, key: &str, mood: Mood) -> String {
        let view = self.view;
        let health = unit.health(view);
        let held = unit
            .task
            .as_deref()
            .and_then(|id| view.task_meta.get(id))
            .is_some_and(|meta| meta.deferred);
        let label = match mood {
            Mood::Asking => return "! needs your decision".into(),
            _ if held => return "⏸ held".into(),
            Mood::Working => {
                let doing = view.doing.get(key);
                doing.map_or("working", |doing| doing_label(*doing))
            }
            Mood::Trouble => "failed",
            Mood::Queued if view.paused => "paused",
            _ => health.name(),
        };
        let sign = if view.execution_queue.contains_key(key) {
            health::stage_glyph(view, key, self.theme)
        } else {
            self.sign(health)
        };
        let detail = match mood {
            Mood::Working | Mood::Trouble => self.detail(unit, key, health),
            _ => String::new(),
        };
        if detail.is_empty() || detail == label {
            format!("{sign} {label}")
        } else {
            format!("{sign} {label} · {detail}")
        }
    }

    fn sign(&self, health: Health) -> String {
        self.theme.status_glyph(health.name()).into()
    }

    /// The agent's own words; before it has any, who the agent is.
    fn detail(&self, unit: &WorkUnit, key: &str, health: Health) -> String {
        let agent = self.view.agents.get(key);
        let Some(agent) = agent.filter(|agent| agent.activity == "starting turn") else {
            return grouped::activity(self.view, unit, key, health);
        };
        let model = agent.model.as_deref().unwrap_or_default();
        let who = [agent.provider.as_str(), model];
        let who: Vec<_> = who.into_iter().filter(|part| !part.is_empty()).collect();
        clean(&who.join(" · "))
    }

    /// Beside the title: what to do now, or who else works on this.
    fn aside(&self, unit: &WorkUnit, key: &str, mood: Mood) -> String {
        if mood == Mood::Asking {
            return match unit.decisions(self.view) {
                0 | 1 => "answer below".into(),
                count => format!("{count} decisions · answer below"),
            };
        }
        let mut others = unit.stages.iter().filter(|member| member.id.0 != key);
        let Some(next) = others.next() else {
            return String::new();
        };
        let sign = health::stage_glyph(self.view, &next.id.0, self.theme);
        let title = job(self.view, &next.id.0).title();
        match others.count() {
            0 => format!("{sign} {title}"),
            more => format!("{sign} {title} +{more}"),
        }
    }

    /// Only somebody at work, or in trouble, has something to say.
    fn say(&self, stage: &mut Stage, node: &Node, person: &Person) {
        let (topic, inks) = match person.mood {
            Mood::Asking => (Topic::Asking, (FLOOR, colors::NEEDS_ME)),
            Mood::Trouble => (Topic::Trouble, (FLOOR, colors::FAILED)),
            _ => (Topic::Busy, (FLOOR, 0xc9d3d0)),
        };
        // Everybody changes the subject at another moment.
        let turn = (self.tick + person.seed % TICKS_PER_QUIP) / TICKS_PER_QUIP + person.seed % 97;
        let mut lines = wrap(
            quips::line(person.job, topic, turn),
            bubble_columns(node.width),
        );
        lines.truncate(3);
        // One row down: the desk's top row is where a link from above arrives.
        stage.bubble(
            (i32::from(node.x) + BUBBLE_X, i32::from(node.y) + 1),
            lines,
            inks,
        );
    }
}

/// What stands on the desk of `seed` and where: more while somebody works.
fn things(seed: u64, width: i32, live: bool) -> Vec<(Gadget, i32)> {
    let mut dice = Dice::new(seed);
    let wanted = if live { 3 } else { 1 + (seed % 2) as usize };
    let mut x = GADGETS_X + dice.roll(5) as i32;
    let mut placed: Vec<(Gadget, i32)> = Vec::new();
    for _ in 0..wanted {
        let start = dice.roll(Gadget::ALL.len());
        let next = (0..Gadget::ALL.len())
            .map(|step| Gadget::ALL[(start + step) % Gadget::ALL.len()])
            .find(|gadget| {
                x + gadget.width() <= width && placed.iter().all(|(other, _)| other != gadget)
            });
        let Some(gadget) = next else {
            break;
        };
        placed.push((gadget, x));
        x += gadget.width() + 3 + dice.roll(6) as i32;
    }
    placed
}
