//! A floor where nothing goes on, seen from outside: a row of windows in the
//! evening. Who waits looks out of one; where the work is done somebody left
//! a lamp, a plant or the cat behind.

use super::art::{Art, Dice, Paint, lit, mix, noise, shaded};
use super::cast::Look;
use super::people::{Person, Pose};
use super::pixmap::Rgb;
use super::props::{BOOKS, STEEL};
use super::rooms::{CONFETTI, Picture, Scene, State};

/// Pixels of the glass of a window, and from one window to the next.
const GLASS: (i32, i32) = (16, 8);
const PITCH: i32 = 20;
/// The first row of the glass.
const TOP: i32 = 2;
/// Glass with nobody behind it, and where a lamp is on.
const DARK: Rgb = 0x1a2140;
const LAMPLIGHT: Rgb = 0xe0a860;
const BRIGHT: Rgb = 0xffdc94;
/// The walls of the building; each floor keeps to one of them.
const WALLS: [Rgb; 5] = [0x5c4656, 0x46506e, 0x4c5c62, 0x66544c, 0x524a70];

/// What is seen in a window.
#[derive(Clone, Copy)]
enum View {
    Empty,
    Curtains(Rgb),
    Blind,
    Plant,
    Lamp,
    Cat(Rgb),
    Books,
}

impl Scene {
    /// The windows of this room instead of what is behind them.
    pub(super) fn facade(&self, tick: i32) -> Picture {
        let wall = WALLS[self.seed as usize % WALLS.len()];
        let mut art = Art::new(self.width, self.height);
        art.rect(0, 0, self.width, self.height, wall);
        for (row, y) in (0..).zip((3..self.height).step_by(3)) {
            let shift = if row % 2 == 1 { 4 } else { 0 };
            art.rect(0, y, self.width, 1, shaded(wall, 0.16));
            for x in ((7 - shift)..self.width).step_by(9) {
                art.rect(x, y - 2, 1, 2, shaded(wall, 0.12));
            }
        }
        art.rect(0, 0, self.width, 1, lit(wall, 0.22));
        // The sign hangs on the wall, not in front of a window.
        let free = self.width - self.sign;
        let windows = ((free - (PITCH - GLASS.0)) / PITCH).max(1);
        let margin = (free - windows * PITCH + PITCH - GLASS.0) / 2;
        let mut dice = Dice::new(self.seed);
        // Somebody left a lamp on in one of them.
        let lamp = dice.below(windows);
        let place = self.place_of_agent(windows, tick);
        for number in 0..windows {
            let left = margin + number * PITCH;
            let kind = dice.below(12);
            let view = match (self.state, kind) {
                _ if place == Some(number) => View::Empty,
                (State::Done, _) if number == lamp => View::Lamp,
                (State::Done, 0..3) => View::Curtains(self.agent.top),
                (State::Done, 3) => {
                    View::Cat([0xe0944a, 0xe8dcc8, 0x8a84a4][self.seed as usize % 3])
                }
                (_, 0..5) => View::Blind,
                (_, 5..7) => View::Plant,
                (_, 7) => View::Books,
                _ => View::Empty,
            };
            let light = self.behind(number, place, tick);
            window(&mut art, left, wall, light, view);
            if place == Some(number) {
                let pose = match self.state {
                    State::Done => Pose::Cheer,
                    State::Waiting | State::Planned => Pose::Stand,
                    _ => Pose::Talk,
                };
                self.look_out(&mut art, left, pose, tick);
            }
        }
        Picture {
            art: match (self.state, self.quiet) {
                (State::Planned, _) => art.blueprint(),
                (_, true) => art.faded(),
                _ => art,
            },
            cut: 0,
            agent: 0,
            floor: wall,
        }
    }

    /// The window somebody stands at: who waits goes from one to another.
    fn place_of_agent(&self, windows: i32, tick: i32) -> Option<i32> {
        const STAYS: i32 = 90;
        match self.state {
            State::Done => self.festive.then(|| self.seed % windows),
            State::Shared | State::Planned => None,
            State::Waiting => {
                let turn = tick / STAYS + self.seed;
                Some(noise(turn) % windows)
            }
            _ => Some(self.seed % windows),
        }
    }

    /// The color of the glass of window `number`.
    fn behind(&self, number: i32, place: Option<i32>, tick: i32) -> Rgb {
        let here = place == Some(number);
        match self.state {
            // The lights of a party change all the time.
            State::Done if self.festive => {
                let color = CONFETTI[((tick >> 3) + number + self.seed) as usize % CONFETTI.len()];
                mix(DARK, color, if here { 0.85 } else { 0.6 })
            }
            State::Waiting if here => 0x5a6c9c,
            State::Working | State::Reviewing | State::Asking | State::Failed => BRIGHT,
            State::Shared if number % 3 == 1 => mix(DARK, LAMPLIGHT, 0.4),
            _ => DARK,
        }
    }

    /// The head of the agent behind the glass that begins at `left`, from the
    /// hair down to the nose.
    fn look_out(&self, art: &mut Art, left: i32, pose: Pose, tick: i32) {
        let look: &Look = self.agent;
        let mut behind = Art::window((0, 0), GLASS);
        let person = Person {
            seed: self.seed % 89,
            ..Person::new(look, pose, tick)
        };
        person.stand(&mut behind, 1, 31);
        for y in 0..GLASS.1 {
            for x in 0..GLASS.0 {
                if let Some(color) = behind.get(x, y) {
                    art.set(left + x, TOP + y, color);
                }
            }
        }
        if self.festive {
            for (row, wide) in [(0, 1), (1, 3)] {
                let color = CONFETTI[(self.seed as usize + row as usize) % CONFETTI.len()];
                art.rect(left + 8 - wide / 2, TOP + row, wide, 1, color);
            }
        }
    }
}

fn window(art: &mut Art, left: i32, wall: Rgb, light: Rgb, view: View) {
    let (width, height) = GLASS;
    let frame = mix(wall, 0xd8d4e8, 0.45);
    art.rect(left - 1, TOP - 1, width + 2, height + 2, frame);
    let light = match view {
        View::Lamp => mix(light, LAMPLIGHT, 0.75),
        _ => light,
    };
    art.rect(left, TOP, width, height, light);
    // The sky is seen in the glass.
    let shine = mix(light, 0x9ab0e8, 0.22);
    art.line((left + 2, TOP + 5), (left + 6, TOP + 1), shine, 1);
    art.line((left + 4, TOP + 6), (left + 9, TOP + 1), shine, 1);
    let bottom = TOP + height;
    match view {
        View::Empty => {}
        View::Curtains(color) => {
            let color = mix(color, 0x2a2048, 0.35);
            for (from, folds) in [(left, 5), (left + width - 5, 5)] {
                art.rect(from, TOP, folds, height, color);
                for fold in (1..folds).step_by(2) {
                    art.rect(from + fold, TOP, 1, height, shaded(color, 0.3));
                }
            }
            art.rect(left, TOP, width, 1, lit(color, 0.2));
        }
        View::Blind => {
            for y in (TOP..TOP + 5).step_by(2) {
                art.rect(left, y, width, 1, 0x8c94b0);
                art.rect(left, y + 1, width, 1, 0x646c8c);
            }
        }
        View::Plant => {
            art.rect(left + 5, bottom - 2, 5, 2, 0xb8683c);
            for (x, y, tall) in [(4, 3, 2), (6, 5, 3), (8, 4, 2), (10, 3, 1)] {
                art.rect(left + x, bottom - 2 - y, 1, y, 0x4c9a5c);
                art.rect(left + x - 1, bottom - 2 - y, 2, tall, 0x6ab870);
            }
        }
        View::Lamp => {
            art.rect(left + 10, bottom - 1, 4, 1, STEEL);
            art.rect(left + 11, bottom - 4, 1, 3, STEEL);
            art.rect(left + 9, bottom - 6, 6, 2, 0xfff2c0);
            art.rect(left + 10, bottom - 7, 4, 1, 0xf0c878);
            art.rect(left + 2, bottom - 2, 5, 2, mix(LAMPLIGHT, 0x4a2c28, 0.6));
        }
        View::Cat(coat) => {
            let dark = mix(coat, 0x20123a, 0.4);
            art.rect(left + 3, bottom - 3, 9, 3, coat);
            art.rect(left + 9, bottom - 5, 5, 4, coat);
            art.set(left + 9, bottom - 6, coat);
            art.set(left + 13, bottom - 6, coat);
            art.rect(left + 10, bottom - 3, 1, 1, dark);
            art.rect(left + 12, bottom - 3, 1, 1, dark);
            art.rect(left + 2, bottom - 1, 6, 1, dark);
        }
        View::Books => {
            for (book, color) in (0..).zip(BOOKS.into_iter().take(6)) {
                let tall = 3 + (book * 7) % 3;
                let color = mix(color, DARK, 0.35);
                art.rect(left + 2 + book * 2, bottom - tall, 2, tall, color);
            }
        }
    }
    // The bar in the middle would cross out a face.
    if !matches!(view, View::Empty | View::Cat(_) | View::Lamp) {
        art.rect(left + width / 2, TOP, 1, height, frame);
    }
    art.rect(left - 2, bottom, width + 4, 1, lit(frame, 0.35));
    art.rect(left - 2, bottom + 1, width + 4, 1, shaded(wall, 0.4));
}
