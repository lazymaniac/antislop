//! The rooms of the building. A theme sets the stage; what goes on in it
//! follows from what the agent does and how its task stands.

use super::art::{Ambience, Art, Light, Paint, glow, lit, mix, noise, shaded};
use super::cast::{CLEANER, ENGINEERS, Look, PROJECT_MANAGER, REVIEWER};
use super::people::{Person, Pose, cat, folder};
use super::pixmap::Rgb;
use super::props::{
    Board, DARK_STEEL, DESK, Desk, Ground, INK, PLAIN, Plant, STEEL, Set, WINDOW, WOOD, Wall,
    Window,
};
use super::screens::Act;
use super::{CLOSED_HEIGHT, Moment};

mod engineers;
mod shared;
mod specialists;

/// Pixels across a room before it is cut to the width it has on screen.
pub(super) const WIDTH: i32 = 120;
const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
/// What falls from the ceiling and lights up the windows at a party.
pub(super) const CONFETTI: [Rgb; 5] = [0xff8ab4, 0x7ad0ff, 0xffd46a, 0x8af0a8, 0xc8a0ff];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Suite {
    Focus,
    Loft,
    OpenSpace,
    Greenhouse,
    HardwareLab,
    Kitchen,
    Arcade,
    Meeting,
    Lounge,
    ServerRoom,
    Lead,
    Planning,
    Quality,
    Testing,
    Security,
    Writing,
    Canteen,
    Standup,
    PingPong,
    Copy,
    Reception,
}

impl Suite {
    #[cfg(test)]
    pub(super) const ALL: [Self; 21] = [
        Self::Focus,
        Self::Loft,
        Self::OpenSpace,
        Self::Greenhouse,
        Self::HardwareLab,
        Self::Kitchen,
        Self::Arcade,
        Self::Meeting,
        Self::Lounge,
        Self::ServerRoom,
        Self::Lead,
        Self::Planning,
        Self::Quality,
        Self::Testing,
        Self::Security,
        Self::Writing,
        Self::Canteen,
        Self::Standup,
        Self::PingPong,
        Self::Copy,
        Self::Reception,
    ];

    fn furnish(self) -> fn(&mut Set<'_>) {
        match self {
            Self::Focus => engineers::focus,
            Self::Loft => engineers::loft,
            Self::OpenSpace => engineers::open,
            Self::Greenhouse => engineers::green,
            Self::HardwareLab => engineers::hwlab,
            Self::Kitchen => engineers::kitchen,
            Self::Arcade => engineers::game,
            Self::Meeting => engineers::meeting,
            Self::Lounge => engineers::lounge,
            Self::ServerRoom => engineers::server,
            Self::Lead => specialists::lead,
            Self::Planning => specialists::war,
            Self::Quality => specialists::quality,
            Self::Testing => specialists::qa,
            Self::Security => specialists::sec,
            Self::Writing => specialists::writer,
            Self::Canteen => shared::canteen,
            Self::Standup => shared::standup,
            Self::PingPong => shared::pingpong,
            Self::Copy => shared::copy,
            Self::Reception => shared::reception,
        }
    }

    /// Where a narrower room begins, `spare` pixels being too many: the board
    /// and the agent stay.
    pub(super) fn crop(self, spare: i32) -> i32 {
        match self {
            Self::Focus
            | Self::Loft
            | Self::Greenhouse
            | Self::HardwareLab
            | Self::Lounge
            | Self::ServerRoom
            | Self::Lead
            | Self::Security => spare,
            Self::Kitchen => spare.min(4),
            Self::Planning => spare.min(5),
            Self::Standup | Self::Reception => spare.min(6),
            Self::PingPong => spare / 2,
            _ => 0,
        }
    }
}

/// How the work in a room stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum State {
    Working,
    Reviewing,
    /// The agent needs a decision.
    Asking,
    Failed,
    Waiting,
    Done,
    /// Proposed only: a drawing of the room.
    Planned,
    /// Not the room of an agent.
    Shared,
}

impl State {
    /// Whether lamps are lit and somebody works.
    pub(super) fn is_live(self) -> bool {
        matches!(
            self,
            Self::Working | Self::Reviewing | Self::Asking | Self::Shared
        )
    }

    fn ambience(self) -> Ambience {
        let (color, figures) = match self {
            Self::Working | Self::Planned => ([0.58, 0.54, 0.68], 0.98),
            Self::Reviewing => ([0.6, 0.56, 0.68], 0.98),
            Self::Asking => ([0.44, 0.4, 0.54], 0.98),
            Self::Failed => ([0.5, 0.34, 0.42], 0.9),
            Self::Waiting => ([0.36, 0.37, 0.54], 0.62),
            Self::Done => ([0.5, 0.47, 0.62], 0.98),
            Self::Shared => ([0.64, 0.6, 0.7], 0.86),
        };
        Ambience { color, figures }
    }
}

/// Everything the picture of a room depends on, besides the time.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Scene {
    pub(super) suite: Suite,
    pub(super) state: State,
    pub(super) act: Act,
    pub(super) agent: &'static Look,
    pub(super) board: Board,
    pub(super) seed: i32,
    /// Pixels it has on screen from wall to wall.
    pub(super) width: i32,
    /// Pixels from the ceiling to the front edge of the floor.
    pub(super) height: i32,
    /// Pixels of a closed front that the sign with the changes takes.
    pub(super) sign: i32,
    /// Nothing happens here, so the room steps back behind the others.
    pub(super) quiet: bool,
    /// Nothing has come from the agent for long, and no command runs either.
    pub(super) drowsy: bool,
    /// How many people wait in front of the room.
    pub(super) queue: i32,
    /// The whole plan is done, and everybody knows.
    pub(super) festive: bool,
    /// What just happened here, and how many ticks ago.
    pub(super) moment: Option<(Moment, i32)>,
}

/// A finished room.
#[derive(Debug, Clone)]
pub(super) struct Picture {
    pub(super) art: Art,
    /// The first pixel of it that is shown.
    pub(super) cut: i32,
    /// The left edge of the agent's head.
    pub(super) agent: i32,
    /// What the floor is made of.
    pub(super) floor: Rgb,
}

impl Scene {
    /// Whether the room is too low to look into it.
    pub(super) fn is_closed(&self) -> bool {
        self.height <= i32::from(CLOSED_HEIGHT) * 4
    }

    /// Whether the work here is celebrated.
    fn cheers(&self) -> bool {
        let approved = matches!(self.moment, Some((Moment::Approved, _)));
        self.state == State::Done && (approved || self.festive)
    }

    pub(super) fn paint(&self, tick: i32) -> Picture {
        if self.is_closed() {
            return self.facade(tick);
        }
        let tick = if self.state == State::Planned {
            0
        } else {
            tick
        };
        let mut room = Set {
            art: Art::new(WIDTH, self.height),
            lights: Vec::new(),
            board: &self.board,
            width: WIDTH,
            height: self.height,
            floor: self.height - 5,
            tick,
            seed: self.seed,
            live: self.state.is_live() || self.cheers(),
            act: match self.state {
                _ if self.drowsy => Act::Idle,
                State::Working | State::Shared => self.act,
                State::Reviewing => Act::Diff,
                State::Asking => Act::Think,
                State::Failed => Act::Fail,
                State::Done => Act::Passed,
                State::Waiting | State::Planned => Act::Idle,
            },
            state: self.state,
            agent: self.agent,
            drowsy: self.drowsy,
            spot: 40,
            hot: (70, self.height - 19),
            front: INK,
        };
        self.suite.furnish()(&mut room);
        let agent = (room.spot - 2).clamp(20, WIDTH - 40);
        match self.state {
            State::Asking => room.ask(agent),
            State::Failed => room.burn(agent),
            State::Done if self.cheers() => {
                room.cheer(agent, self.moment.map(|(_, since)| since));
            }
            State::Done => room.evening(),
            _ => {}
        }
        let cut = self.suite.crop(WIDTH - self.width);
        if let Some((Moment::SentBack, since)) = self.moment
            && self.state.is_live()
        {
            room.hand_back(agent, since, cut);
        }
        room.line_up(self.queue, (cut, self.width), agent);
        let art = if self.state == State::Planned {
            room.art.blueprint()
        } else {
            let mood = if self.cheers() {
                State::Working
            } else {
                self.state
            };
            room.art.lit_by(&room.lights, &mood.ambience())
        };
        Picture {
            art: if self.quiet { art.faded() } else { art },
            cut,
            agent,
            floor: room.front,
        }
    }
}

/// `turn` in radians, `height` pixels up and down.
fn wave(turn: f32, height: f32) -> i32 {
    (turn.sin() * height).round() as i32
}

/// A colleague; `seed` keeps them out of step with the others.
fn someone(look: &'static Look, pose: Pose, seed: i32) -> Person<'static> {
    Person {
        seed,
        ..Person::new(look, pose, 0)
    }
}

/// What somebody waiting does with their time.
fn pastime(home: Pose, seed: i32) -> Pose {
    if matches!(home, Pose::Beanbag | Pose::Sofa | Pose::Floor) {
        return home;
    }
    let seated = matches!(home, Pose::Type | Pose::Ball | Pose::FeetUp);
    match (seed % 5, seated) {
        (0, true) => Pose::SipSeated,
        (1 | 4, true) => Pose::Think,
        (2, true) => Pose::Read,
        (_, true) => Pose::Sleep,
        (1 | 4, false) => Pose::Phone,
        (_, false) => Pose::Sip,
    }
}

impl Set<'_> {
    /// Adds a colleague where people are at work.
    fn extra(&mut self, (x, y): (i32, i32), person: Person<'_>) {
        if self.live || self.state == State::Failed {
            let tick = self.tick + person.seed * 13;
            Person { tick, ..person }.stand(&mut self.art, x, y);
        }
    }

    /// Whoever waits for the work here stands in line at the wall far from
    /// the agent, in the `width` columns from `cut` on that are to be seen.
    fn line_up(&mut self, waiting: i32, (cut, width): (i32, i32), agent: i32) {
        const MOST: i32 = 3;
        const STEP: i32 = 13;
        const KILL_TIME: [Pose; 3] = [Pose::Stand, Pose::Phone, Pose::Sip];
        let to_the_left = agent - cut < width / 2;
        for place in (0..waiting.min(MOST)).rev() {
            let from_wall = 4 + (waiting.min(MOST) - 1 - place) * STEP;
            let x = if to_the_left {
                cut + width - from_wall - 14
            } else {
                cut + from_wall
            };
            let who = (self.seed + place * 3) as usize;
            let person = Person {
                flip: to_the_left,
                ..someone(
                    &ENGINEERS[who % ENGINEERS.len()],
                    KILL_TIME[who % KILL_TIME.len()],
                    place + 5,
                )
            };
            self.extra((x, self.floor + 4), person);
        }
    }

    /// Seats the agent; what is furnished later stands in front of it.
    fn place(&mut self, x: i32, home: Pose) {
        self.spot = x;
        let y = self.floor + 3;
        let seated = matches!(home, Pose::Type | Pose::Ball);
        let agent = Person {
            seed: self.seed % 89,
            ..Person::new(self.agent, home, self.tick)
        };
        match self.state {
            _ if self.drowsy => {
                Person {
                    pose: if seated { Pose::Sleep } else { home },
                    asleep: true,
                    ..agent
                }
                .stand(&mut self.art, x, y);
                self.snore(x + 18, y - 30);
            }
            State::Working => {
                let pose = match (self.act, home) {
                    (Act::Read, Pose::Sofa) => Pose::Read,
                    (Act::Run, _) if seated => Pose::Watch,
                    (Act::Think | Act::Read, _) if seated => Pose::Think,
                    (Act::Talk, _) if seated => Pose::Phone,
                    _ => home,
                };
                Person { pose, ..agent }.stand(&mut self.art, x, y);
                if self.act == Act::Think {
                    self.thoughts(
                        x + 12,
                        y - if seated || home == Pose::StandType {
                            36
                        } else {
                            33
                        },
                    );
                }
            }
            State::Reviewing => {
                let pose = if seated { Pose::Watch } else { home };
                Person { pose, ..agent }.stand(&mut self.art, x, y);
                let beside = if x > 30 { x - 22 } else { x + 18 };
                let reviewer = Person {
                    seed: 3,
                    ..Person::new(&REVIEWER, Pose::Magnify, self.tick)
                };
                reviewer.stand(&mut self.art, beside, y + 1);
            }
            State::Waiting => {
                const BOOKS: [Rgb; 3] = [0xc2453e, 0x3f8fb0, 0xe2a63c];
                let pose = pastime(home, self.seed);
                let item = Some(BOOKS[(self.seed % 3) as usize]);
                Person {
                    pose,
                    item,
                    ..agent
                }
                .stand(&mut self.art, x, y);
                if pose == Pose::Sleep {
                    self.snore(x + 18, y - 30);
                }
            }
            // Asking and in trouble they come to the front; else nobody is in.
            _ => {}
        }
    }

    /// Three dots that come one after another.
    fn thoughts(&mut self, x: i32, y: i32) {
        let dots = (self.tick >> 3) % 4;
        for dot in 0..dots {
            let up = i32::from(dot == dots - 1);
            self.rect(x + dot * 4, y - up, 2, 2, glow(0xffffff));
        }
    }

    fn snore(&mut self, x: i32, y: i32) {
        const LETTERS: [&[&str]; 2] = [&["zzz", "..z", ".z.", "zzz"], &["zz", ".z", "z."]];
        for (index, letter) in (0..).zip(LETTERS) {
            let way = (self.tick + index * 20) % 40;
            if way < 34 {
                self.stamp(x + (way >> 3), y - (way >> 2), letter, |ink| {
                    (ink == b'z').then_some(glow(0xc8d4ff))
                });
            }
        }
    }

    /// The agent steps into the light and waves for a decision.
    fn ask(&mut self, x: i32) {
        let (floor, tick) = (self.floor, self.tick);
        for y in 0..4 {
            for dx in -18..=18 {
                let far = (dx as f32 / 18.0).powi(2) + ((y as f32 - 1.5) / 2.0).powi(2);
                if far <= 1.0
                    && let Some(color) = self.art.get(x + 7 + dx, floor + 1 + y)
                {
                    self.set(x + 7 + dx, floor + 1 + y, mix(color, 0xffe08a, 0.55));
                }
            }
        }
        Person::new(self.agent, Pose::Wave, tick).stand(&mut self.art, x, floor + 4);
        self.dim(0.5);
        let reach = self.height + 30;
        let gold = [1.1, 0.92, 0.55];
        self.light(Light::beam((x + 7, -6), reach, (9.0, 0.5), gold, 1.0));
        let warm = [1.0, 0.76, 0.36];
        self.light(Light::round((x + 7, floor - 12), (44, 34), warm, 0.4));
    }

    fn dim(&mut self, share: f32) {
        for light in &mut self.lights {
            *light = light.dimmed(share);
        }
    }

    /// The alarm turns, the computer smokes and the agent panics.
    fn burn(&mut self, agent: i32) {
        let (tick, middle) = (self.tick, WIDTH / 2);
        self.dim(0.35);
        let beam = wave(tick as f32 / 4.0 + QUARTER, WIDTH as f32 * 0.45);
        let red = [1.25, 0.42, 0.36];
        self.light(Light::round((middle + beam, 6), (66, 50), red, 0.8));
        let deep = [1.1, 0.2, 0.2];
        self.light(Light::round((middle - beam, 12), (36, 34), deep, 0.5));
        let lamp = if (tick >> 1) % 2 == 1 {
            0xff5f4a
        } else {
            0xffa88a
        };
        self.rect(middle - 3, 3, 7, 6, INK);
        self.rect(middle - 3, 4, 7, 4, glow(lamp));

        let (x, y) = self.hot;
        for puff in 0..10 {
            let way = (tick * 4 / 5 + puff * 5) % 34;
            let drift = wave(way as f32 / 5.0 + puff as f32, 3.0);
            let left = x + drift + (puff % 3 - 1) * 4;
            let smoke = mix(0x7a6a7a, 0x2a2438, way as f32 / 34.0);
            self.disc(left, y - 3 - way * 7 / 10, 1 + way / 8, 1 + way / 8, smoke);
        }
        for flame in 0..11 {
            let tall = 3 + ((tick >> 1) + flame * 3) % 5 + flame % 3 * 2;
            for row in 0..tall {
                let color = match row * 20 / tall {
                    0..8 => 0xfff0a0,
                    8..15 => 0xffa83c,
                    _ => 0xf0543c,
                };
                self.set(x - 5 + flame, y + 4 - row, glow(color));
            }
        }
        self.light(Light::round((x, y), (26, 22), [1.0, 0.6, 0.25], 0.8));
        if tick % 14 < 6 {
            for spark in 0..6 {
                let left = x + noise(tick + spark) % 24 - 12;
                let top = y - 6 - noise(tick * 3 + spark) % 10;
                self.set(left, top, glow(0xffe890));
            }
        }
        let person = Person::new(self.agent, Pose::Panic, tick);
        person.stand(&mut self.art, (agent - 8).max(16), self.floor + 4);
    }

    /// The work was approved: joy, and confetti from the ceiling. It falls
    /// once, or for as long as the party goes on.
    fn cheer(&mut self, x: i32, since: Option<i32>) {
        let (tick, floor) = (self.tick, self.floor);
        let hop = [0, 1, 3, 1][((tick >> 1) % 4) as usize];
        let warm = [1.0, 0.86, 0.6];
        self.light(Light::round((x + 7, floor - 16), (50, 36), warm, 0.45));
        Person::new(self.agent, Pose::Cheer, tick).stand(&mut self.art, x, floor + 4 - hop);
        for piece in 0..64 {
            let start = noise(piece * 7 + self.seed) % 60;
            let speed = 2 + piece % 3;
            let y = match since {
                Some(since) => since * speed / 2 - start,
                None => (tick * speed / 3 + start * 5) % (self.height + 24),
            };
            let sway = wave((tick + piece * 9) as f32 / 5.0, 2.0);
            let x = noise(piece * 31 + self.seed) % self.width + sway;
            if (3..self.height - 1).contains(&y) {
                let color = CONFETTI[piece as usize % CONFETTI.len()];
                // The pieces turn while they fall.
                let wide = if (tick / 2 + piece) % 3 == 0 { 1 } else { 2 };
                self.rect(x, y, wide, 3 - wide, glow(color));
            }
        }
    }

    /// The reviewer walks in from the nearer side, throws the author a folder
    /// with what is wrong and leaves. `cut` is the first pixel on screen.
    fn hand_back(&mut self, author: i32, since: i32, cut: i32) {
        const COMES: i32 = 26;
        const THROWS: i32 = 8;
        const TALKS: i32 = 18;
        const FOLDER: Rgb = 0xe2923c;
        let from_left = author - cut > 34;
        let (outside, beside) = if from_left {
            (cut - 22, author - 28)
        } else {
            (WIDTH + 8, author + 34)
        };
        let way = |share: f32| outside + ((beside - outside) as f32 * share).round() as i32;
        let thrown = since - COMES;
        let gone = thrown - THROWS - TALKS;
        let (x, pose) = match (thrown, gone) {
            (..0, _) => (way(since as f32 / COMES as f32), Pose::Walk),
            (_, ..0) => (beside, Pose::Talk),
            _ => (way(1.0 - gone as f32 / COMES as f32), Pose::Walk),
        };
        let reviewer = Person {
            flip: from_left == (gone >= 0),
            item: (thrown < 0).then_some(FOLDER),
            ..Person::new(&REVIEWER, pose, self.tick)
        };
        let ground = self.floor + 4;
        if gone < COMES {
            reviewer.stand(&mut self.art, x, ground);
        }
        if (0..THROWS).contains(&thrown) {
            let share = thrown as f32 / THROWS as f32;
            let x = beside + ((author - beside) as f32 * share) as i32;
            let up = (share * std::f32::consts::PI).sin() * 9.0;
            folder(&mut self.art, (x, ground - 20 - up as i32), FOLDER);
        }
    }

    /// The work is done and everybody has gone. Almost.
    fn evening(&mut self) {
        const COATS: [Rgb; 3] = [0xe0944a, 0xe8dcc8, 0x6a6484];
        let (seed, floor) = (self.seed, self.floor);
        let tick = self.tick + seed % 50;
        match seed % 5 {
            kind @ (0 | 1) => {
                let coat = COATS[(seed % 3) as usize];
                let at = (18 + seed % 70, floor + 4);
                cat(&mut self.art, at, coat, kind == 1, tick);
            }
            2 => {
                let way = (tick + seed) % 180;
                let x = if way < 90 { 10 + way } else { 190 - way };
                self.rect(x, floor + 1, 13, 2, 0x4c5478);
                self.rect(x + 1, floor, 11, 1, 0xc8d0e4);
                self.rect(x + 5, floor - 1, 3, 1, glow(0x5fe08a));
            }
            3 => {
                let way = (tick * 7 / 20 + seed) % 150;
                let away = way < 75;
                let x = if away { 14 + way } else { 164 - way };
                let cleaner = Person {
                    seed: 3,
                    flip: !away,
                    ..Person::new(&CLEANER, Pose::Mop, tick)
                };
                cleaner.stand(&mut self.art, x, floor + 3);
                let lamp = (x + 9, floor - 14);
                self.light(Light::round(lamp, (36, 30), [1.0, 0.85, 0.6], 0.4));
            }
            _ => {}
        }
    }
}
