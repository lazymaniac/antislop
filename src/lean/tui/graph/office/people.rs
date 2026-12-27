//! How people and the office cat are drawn. Everybody has exactly two arms,
//! whatever they do with them.

use super::art::{Art, Paint, glow, lit, mix, noise};
use super::cast::{Look, Outfit};
use super::pixmap::Rgb;

/// What somebody is seen doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Pose {
    /// At a desk, on a chair.
    Type,
    /// The same on a gym ball.
    Ball,
    /// At a standing desk.
    StandType,
    /// On a bar stool.
    Stool,
    /// Feet on the desk, keyboard on the lap.
    FeetUp,
    Beanbag,
    Sofa,
    /// On the floor, legs crossed.
    Floor,
    Read,
    Sip,
    SipSeated,
    Think,
    /// Arms folded, watching a command run.
    Watch,
    Sleep,
    Wave,
    Phone,
    Panic,
    Point,
    Clipboard,
    Magnify,
    Solder,
    Carry,
    Mop,
    Talk,
    Laugh,
    /// Both arms up, for joy.
    Cheer,
    Walk,
    Stand,
}

impl Pose {
    #[cfg(test)]
    pub(super) const ALL: [Self; 28] = [
        Self::Type,
        Self::Ball,
        Self::StandType,
        Self::Stool,
        Self::FeetUp,
        Self::Beanbag,
        Self::Sofa,
        Self::Floor,
        Self::Read,
        Self::Sip,
        Self::SipSeated,
        Self::Think,
        Self::Watch,
        Self::Sleep,
        Self::Wave,
        Self::Phone,
        Self::Panic,
        Self::Point,
        Self::Clipboard,
        Self::Magnify,
        Self::Solder,
        Self::Carry,
        Self::Mop,
        Self::Talk,
        Self::Laugh,
        Self::Cheer,
        Self::Walk,
        Self::Stand,
    ];

    /// How high above the floor somebody sits; `None` for whoever stands.
    fn seat(self, tick: i32) -> Option<i32> {
        Some(match self {
            Self::Type | Self::Read | Self::SipSeated | Self::Think | Self::Watch => 9,
            Self::Sleep => 9,
            Self::Ball if (tick >> 2) % 4 == 1 => 11,
            Self::Ball => 10,
            Self::FeetUp | Self::Sofa => 8,
            Self::Beanbag => 4,
            Self::Floor => 3,
            Self::Stool => 15,
            _ => return None,
        })
    }

    fn types(self) -> bool {
        matches!(
            self,
            Self::Type | Self::Ball | Self::StandType | Self::Stool
        )
    }

    fn excited(self) -> bool {
        matches!(self, Self::Wave | Self::Panic | Self::Laugh | Self::Cheer)
    }
}

/// Somebody in the middle of something.
#[derive(Debug, Clone, Copy)]
pub(super) struct Person<'a> {
    pub(super) look: &'a Look,
    pub(super) pose: Pose,
    pub(super) tick: i32,
    /// Keeps two people from blinking and moving in step.
    pub(super) seed: i32,
    /// Looks to the left.
    pub(super) flip: bool,
    /// Nodded off in the middle of it.
    pub(super) asleep: bool,
    pub(super) mug: Option<Rgb>,
    /// The color of the book, box or folder in their hands.
    pub(super) item: Option<Rgb>,
}

impl<'a> Person<'a> {
    pub(super) fn new(look: &'a Look, pose: Pose, tick: i32) -> Self {
        Self {
            look,
            pose,
            tick,
            seed: 0,
            flip: false,
            asleep: false,
            mug: None,
            item: None,
        }
    }

    /// Paints them with the left edge of the head at `x` and the feet on the
    /// row `y`.
    pub(super) fn stand(&self, art: &mut Art, x: i32, y: i32) {
        let sketch = Sketch::new(self).draw();
        let left = if self.flip {
            x - (sketch.width() - HEAD - SHOULDER)
        } else {
            x - SHOULDER
        };
        art.put_figure(&sketch, (left, y - FEET), self.flip);
    }
}

/// Columns of a head.
const HEAD: i32 = 14;
/// Where the shoulder and the feet are on a sketch.
const SHOULDER: i32 = 26;
const FEET: i32 = 54;

/// The hues of the skin, the clothes and the shoes.
struct Hues {
    skin: Rgb,
    skin_dark: Rgb,
    sleeve: Rgb,
    sleeve_dark: Rgb,
    pants: Rgb,
    pants_dark: Rgb,
    pants_light: Rgb,
    shoes: Rgb,
}

impl Hues {
    fn new(look: &Look) -> Self {
        let night = 0x1a0f38;
        let sleeve = match look.outfit {
            Outfit::Vest { shirt, .. } => mix(shirt, night, 0.2),
            _ => mix(look.top, night, 0.2),
        };
        Self {
            skin: look.skin,
            skin_dark: mix(look.skin, 0x7a2f4a, 0.28),
            sleeve,
            sleeve_dark: mix(sleeve, night, 0.28),
            pants: look.pants,
            pants_dark: mix(look.pants, 0x100828, 0.32),
            pants_light: mix(look.pants, 0xffffff, 0.14),
            shoes: look.shoes,
        }
    }
}

struct Sketch<'a> {
    art: Art,
    person: &'a Person<'a>,
    hues: Hues,
    tick: i32,
    seat: Option<i32>,
    hip: i32,
    /// The top of the shoulders.
    chest: i32,
    lean: i32,
    head: (i32, i32),
}

impl<'a> Sketch<'a> {
    fn new(person: &'a Person<'a>) -> Self {
        let pose = person.pose;
        let tick = person.tick + person.seed * 3;
        let seat = pose.seat(tick);
        let hip = FEET - seat.unwrap_or(8);
        let bounces = match pose {
            Pose::Walk => (tick >> 1) % 2,
            Pose::Panic | Pose::Laugh | Pose::Cheer => (tick >> 1) % 2,
            _ => 0,
        };
        let lean = match pose {
            Pose::FeetUp => 7,
            Pose::Beanbag => 5,
            Pose::Watch => 2,
            _ => 0,
        };
        let chest = hip - 10 - bounces;
        let drop = match (person.asleep, pose) {
            (_, Pose::Sleep) => (4, 4),
            (true, _) => (2, 2),
            _ => (0, 0),
        };
        let head = (SHOULDER - lean + drop.0, chest - 13 + drop.1);
        Self {
            art: Art::new(72, 56),
            hues: Hues::new(person.look),
            person,
            tick,
            seat,
            hip,
            chest,
            lean,
            head,
        }
    }

    fn draw(mut self) -> Art {
        self.legs();
        self.far_arm();
        torso(
            &mut self.art,
            (SHOULDER, self.chest),
            self.person.look,
            self.lean,
        );
        if matches!(self.person.look.outfit, Outfit::LabCoat { .. }) && self.seat.is_none() {
            self.art.rect(SHOULDER, self.hip, 4, 4, 0xe0e2ec);
            self.art.rect(SHOULDER + 9, self.hip, 3, 4, 0xc0c4d4);
        }
        self.face();
        self.near_arm();
        self.art
    }

    fn legs(&mut self) {
        let (hip, tick) = (self.hip, self.tick);
        let Hues {
            pants,
            pants_dark,
            pants_light,
            shoes,
            ..
        } = self.hues;
        let sole = mix(shoes, 0, 0.35);
        let far_shoe = mix(shoes, 0, 0.3);
        let (x, art) = (SHOULDER, &mut self.art);
        match (self.person.pose, self.seat) {
            (Pose::FeetUp, _) => {
                art.line((x + 4, hip - 2), (x + 23, hip - 5), pants, 4);
                art.line((x + 4, hip - 2), (x + 23, hip - 5), pants_light, 1);
                art.rect(x + 25, hip - 10, 3, 7, shoes);
                art.rect(x + 25, hip - 10, 3, 1, mix(shoes, 0xffffff, 0.3));
            }
            (Pose::Beanbag, _) => {
                art.line((x + 3, hip - 1), (x + 13, hip - 6), pants_dark, 4);
                art.line((x + 15, hip - 6), (x + 18, FEET - 4), pants_dark, 3);
                art.rect(x + 18, FEET - 2, 5, 2, far_shoe);
                art.line((x + 3, hip), (x + 11, hip - 5), pants, 4);
                art.line((x + 13, hip - 5), (x + 15, FEET - 3), pants, 3);
                art.rect(x + 15, FEET - 1, 5, 2, shoes);
            }
            (Pose::Floor, _) => {
                art.rect(x - 3, FEET - 4, 19, 4, pants);
                art.rect(x - 3, FEET - 4, 19, 1, pants_light);
                art.rect(x + 2, FEET - 2, 10, 1, pants_dark);
                art.rect(x - 4, FEET - 2, 3, 2, shoes);
                art.rect(x + 14, FEET - 2, 4, 2, shoes);
            }
            (pose, Some(_)) => {
                let knee = x + 12;
                let ground = if pose == Pose::Stool { FEET - 5 } else { FEET };
                art.rect(x + 1, hip - 2, 12, 5, pants);
                art.rect(x + 1, hip - 2, 12, 1, pants_light);
                art.rect(knee - 4, hip + 2, 3, ground - hip - 4, pants_dark);
                art.rect(knee - 4, ground - 2, 5, 2, far_shoe);
                art.rect(knee - 1, hip + 1, 4, ground - hip - 3, pants);
                art.rect(knee + 2, hip + 1, 1, ground - hip - 3, pants_dark);
                art.rect(knee - 1, ground - 2, 6, 2, shoes);
                art.rect(knee - 1, ground - 1, 6, 1, sole);
            }
            (pose, None) => {
                let stride = match pose {
                    Pose::Walk => [0, 3, 0, -3][((tick >> 1) % 4) as usize],
                    _ => 0,
                };
                let near = (x + 7, stride, pants, shoes);
                for (left, step, leg, shoe) in [(x + 2, -stride, pants_dark, far_shoe), near] {
                    art.line((left, hip), (left + step, FEET - 6), leg, 4);
                    art.rect(left + step, FEET - 2, 6, 2, shoe);
                    art.rect(left + step, FEET - 1, 6, 1, mix(shoe, 0, 0.35));
                }
                art.rect(x + 1, hip, 11, 2, pants);
            }
        }
    }

    /// An arm from the shoulder over the elbow to the hand, relative to the
    /// shoulders.
    fn arm(&mut self, joints: [(i32, i32); 3], far: bool) {
        let hues = &self.hues;
        let (sleeve, skin) = if far {
            (hues.sleeve_dark, hues.skin_dark)
        } else {
            (hues.sleeve, hues.skin)
        };
        let forearm = if self.person.look.outfit.bares_arms() {
            skin
        } else {
            sleeve
        };
        let [shoulder, elbow, hand] = joints.map(|(x, y)| (SHOULDER + x, self.chest + y));
        self.art.line(shoulder, elbow, sleeve, 3);
        self.art.line(elbow, hand, forearm, 3);
        self.art.rect(hand.0 + 1, hand.1, 3, 3, skin);
    }

    fn far_arm(&mut self) {
        let step = self.tick % 2;
        match self.person.pose {
            Pose::Panic => self.arm([(9, 2), (15, -1), (12, -9 - step)], true),
            Pose::Cheer => {
                let sway = (tick_of(self.tick) + 1) % 3;
                self.arm([(9, 2), (15, -3), (15 + sway, -11)], true);
            }
            Pose::Carry => self.arm([(8, 2), (11, 4), (16, 3)], true),
            pose if pose.types() => self.arm([(8, 2), (11, 5), (16, 5 - step)], true),
            _ => {}
        }
    }

    fn near_arm(&mut self) {
        let (x, y) = (SHOULDER, self.chest);
        let (skin, tick) = (self.hues.skin, self.tick);
        let step = tick % 2;
        let sway = [0, 1, 2, 1][((tick >> 1) % 4) as usize];
        match self.person.pose {
            pose if pose.types() => self.arm([(2, 2), (6, 6), (13, 5 - step)], false),
            Pose::FeetUp => {
                self.arm([(-3, 3), (1, 7), (7, 7 - step)], false);
                self.art.rect(x + 8, y + 9, 10, 1, 0xe8ecf4);
                self.art.rect(x + 8, y + 10, 10, 1, 0x6a7090);
            }
            pose @ (Pose::Beanbag | Pose::Sofa | Pose::Floor) => {
                let (dx, dy, back) = match pose {
                    Pose::Beanbag => (6, 6, 3),
                    Pose::Sofa => (7, 7, 0),
                    _ => (7, 8, 0),
                };
                let (left, top) = (x + dx, y + dy);
                self.art.rect(left, top, 11, 1, 0xc8ccd8);
                self.art
                    .line((left + 11, top - 1), (left + 13, top - 8), 0x8a90b0, 2);
                self.art.rect(left + 11, top - 7, 1, 6, glow(0x9fe8ff));
                self.arm([(2 - back, 3), (2, 6), (7 + step, dy - 3)], false);
            }
            Pose::Read => self.book(),
            Pose::Sip | Pose::SipSeated => {
                let up = if tick % 70 < 20 { 6 } else { 0 };
                let mug = self.person.mug.unwrap_or(0xf4f0e4);
                self.arm([(2, 2), (6, 6), (10, 2 - up)], false);
                self.art.rect(x + 12, y - up, 5, 5, mug);
                self.art.rect(x + 17, y + 1 - up, 1, 3, mug);
                self.art.rect(x + 13, y + 2 - up, 2, 1, 0xe0644c);
            }
            Pose::Think => {
                self.arm([(3, 2), (8, 5), (8, -2)], false);
                self.art.rect(self.head.0 + 8, self.head.1 + 11, 3, 3, skin);
            }
            Pose::Watch => {
                let (sleeve, dark) = (self.hues.sleeve, self.hues.sleeve_dark);
                self.art.line((x + 1, y + 3), (x + 4, y + 6), sleeve, 3);
                self.art.rect(x + 3, y + 5, 10, 3, sleeve);
                self.art.rect(x + 3, y + 7, 10, 1, dark);
                self.art.rect(x + 12, y + 4, 3, 3, skin);
            }
            Pose::Wave => {
                let dark = self.hues.sleeve_dark;
                self.art.line((x + 9, y + 2), (x + 13, y + 6), dark, 3);
                self.art.rect(x + 11, y + 8, 3, 3, skin);
                self.arm([(0, 2), (-5, -2), (sway - 7, -10)], false);
                for (finger, top) in [(-7, -13), (-5, -13), (-3, -12)] {
                    self.art.rect(x + finger + sway, y + top, 1, 3, skin);
                }
            }
            Pose::Phone => {
                let (hx, hy) = self.head;
                self.arm([(3, 2), (8, 4), (9, -3)], false);
                self.art.rect(hx + 11, hy + 5, 3, 8, 0x22223a);
                self.art.rect(hx + 11, hy + 6, 1, 5, glow(0x7ff0c8));
                self.art.rect(x + 9, y - 3, 3, 3, skin);
            }
            Pose::Panic => self.arm([(1, 2), (-5, -1), (-3, -9 - step)], false),
            Pose::Cheer => self.arm([(1, 2), (-5, -3), (-6 - tick_of(tick) % 3, -11)], false),
            Pose::Walk if let Some(color) = self.person.item => {
                self.arm([(2, 2), (6, 6), (10, 5)], false);
                folder(&mut self.art, (x + 11, y - 1), color);
                self.art.rect(x + 11, y + 5, 3, 3, skin);
            }
            Pose::Point => {
                let up = (tick >> 3) % 2;
                self.arm([(3, 2), (10, 0), (14, -6 - up)], false);
                self.art
                    .line((x + 17, y - 6 - up), (x + 23, y - 12 - up), 0xe8d8a8, 1);
            }
            Pose::Clipboard => self.clipboard(),
            Pose::Magnify => {
                let up = (tick >> 3) % 3;
                self.arm([(4, 2), (10, 2), (13, up - 4)], false);
                self.art.disc(x + 19, y - 8 + up, 4, 4, 0xd8dce8);
                self.art.disc(x + 19, y - 8 + up, 3, 3, glow(0xc8f0ff));
                self.art.rect(x + 17, y - 10 + up, 2, 1, glow(0xffffff));
                self.art
                    .line((x + 16, y - 4 + up), (x + 14, y - 2 + up), 0x8a5236, 2);
            }
            Pose::Solder => {
                let (hx, hy) = self.head;
                self.arm([(3, 2), (8, 6), (12, 4 - sway)], false);
                self.art
                    .line((x + 15, y + 5 - sway), (x + 20, y + 7 - sway), 0xe0644c, 2);
                self.art.rect(x + 21, y + 8 - sway, 1, 1, glow(0xfff0a0));
                self.art.rect(hx + 5, hy + 6, 9, 4, 0x2a2a40);
                self.art.rect(hx + 6, hy + 7, 3, 2, 0x6ae0c0);
                self.art.rect(hx + 10, hy + 7, 3, 2, 0x6ae0c0);
            }
            Pose::Sleep => {
                self.art.rect(x + 4, y + 5, 15, 3, self.hues.sleeve);
                self.art.rect(x + 18, y + 5, 3, 3, skin);
            }
            Pose::Carry => {
                let box_color = self.person.item.unwrap_or(0xc8965c);
                self.arm([(2, 2), (5, 6), (11, 6)], false);
                self.art.boxed(x + 13, y - 4, 13, 11, box_color);
                self.art.rect(x + 18, y - 4, 3, 11, 0xe8c890);
                self.art.rect(x + 12, y + 4, 3, 3, skin);
            }
            pose @ (Pose::Talk | Pose::Laugh) => {
                let gesture = if pose == Pose::Talk {
                    [0, 2, 4, 2][((tick >> 2) % 4) as usize]
                } else {
                    0
                };
                self.arm([(3, 2), (8, 5), (12, 3 - gesture)], false);
                if let Some(mug) = self.person.mug {
                    self.art.rect(x - 4, y + 4, 4, 5, mug);
                    self.art
                        .line((x + 1, y + 3), (x - 1, y + 6), self.hues.sleeve_dark, 3);
                }
            }
            Pose::Mop => {
                let push = [0, 3, 6, 3][((tick >> 2) % 4) as usize];
                let half = push >> 1;
                self.arm([(3, 2), (8, 4), (12 + half, 2)], false);
                self.art.line(
                    (x + 14 + half, y - 6),
                    (x + 18 + push, FEET - 3),
                    0xe0c090,
                    1,
                );
                self.art.rect(x + 13 + push, FEET - 3, 11, 3, 0xf0ece4);
                self.art.rect(x + 13 + push, FEET - 1, 11, 1, 0x9fb4c8);
            }
            _ => {
                self.art
                    .line((x + 1, y + 2), (x, y + 7), self.hues.sleeve, 3);
                self.art.rect(x, y + 9, 3, 3, skin);
            }
        }
    }

    fn book(&mut self) {
        let (x, y) = (SHOULDER, self.chest);
        let cover = self.person.item.unwrap_or(0xc2453e);
        self.arm([(2, 2), (6, 6), (11, 3)], false);
        self.art.rect(x + 13, y - 2, 9, 8, cover);
        self.art.rect(x + 14, y - 2, 7, 7, 0xf6eedc);
        self.art.rect(x + 17, y - 2, 1, 7, 0xc8b89c);
        for row in 0..3 {
            self.art.rect(x + 15, y - 1 + row * 2, 2, 1, 0x9a90a0);
            self.art.rect(x + 18, y - 1 + row * 2, 2, 1, 0x9a90a0);
        }
        self.art.rect(x + 12, y + 3, 3, 3, self.hues.skin);
    }

    fn clipboard(&mut self) {
        let (x, y) = (SHOULDER, self.chest);
        self.arm([(2, 2), (6, 6), (10, 5)], false);
        self.art.rect(x + 12, y - 2, 9, 11, 0xa8683c);
        self.art.rect(x + 13, y - 1, 7, 9, 0xf8f4e8);
        self.art.rect(x + 15, y - 3, 3, 2, 0xc8ccd8);
        for (row, mark) in (0..).zip([0x3fae6a, 0x3fae6a, 0xe0483c]) {
            self.art.rect(x + 14, y + 1 + row * 2, 1, 1, mark);
            self.art.rect(x + 16, y + 1 + row * 2, 3, 1, 0x8a90a8);
        }
        self.art.rect(x + 11, y + 5, 3, 3, self.hues.skin);
    }

    fn face(&mut self) {
        let look = self.person.look;
        let pose = self.person.pose;
        let (x, y) = self.head;
        let rows = look.head;
        let top = y + 14 - rows.len() as i32;
        let art = &mut self.art;
        art.rect(x + 4, y + 12, 5, 2, self.hues.skin_dark);
        art.stamp(x, top, rows, |letter| ink(look, letter));

        let letters = |wanted: u8| {
            (0..).zip(rows).flat_map(move |(row, line)| {
                (0..)
                    .zip(line.bytes())
                    .filter(move |(_, letter)| *letter == wanted)
                    .map(move |(column, _)| (column, row))
            })
        };
        let eyes: Vec<(i32, i32)> = letters(b'e').collect();
        let upper = |eye: &(i32, i32)| eyes.contains(&(eye.0, eye.1 + 1));
        let asleep = self.person.asleep || pose == Pose::Sleep;
        let blinks = asleep || (self.tick + self.person.seed * 11) % 47 < 2;
        if blinks {
            for eye in &eyes {
                let color = if upper(eye) {
                    look.skin
                } else {
                    mix(look.skin, 0x3a1a30, 0.6)
                };
                art.set(x + eye.0, top + eye.1, color);
            }
        } else if matches!(pose, Pose::Wave | Pose::Panic) {
            // Wide open: the white shows.
            for eye in &eyes {
                art.set(x + eye.0 - 1, top + eye.1, 0xffffff);
            }
        }
        let speaks = matches!(pose, Pose::Talk | Pose::Phone) && (self.tick >> 2) % 3 != 0;
        if (pose.excited() || speaks)
            && let Some((column, row)) = letters(b'm').next()
        {
            art.rect(x + column, top + row, 3, 2, 0x6a1a2c);
            if matches!(pose, Pose::Laugh | Pose::Wave | Pose::Cheer) {
                art.rect(x + column, top + row, 3, 1, 0xffffff);
            }
        }
        if let Some(color) = look.headphones {
            art.line((x + 1, top + 4), (x + 4, top - 1), 0x2a2a40, 2);
            art.rect(x + 4, top - 2, 6, 2, 0x2a2a40);
            art.rect(x + 4, top - 2, 6, 1, 0x5a5a7a);
            art.rect(x, top + 6, 4, 6, color);
            art.rect(x, top + 6, 1, 6, mix(color, 0, 0.35));
            art.rect(x + 1, top + 7, 1, 3, mix(color, 0xffffff, 0.5));
        }
    }
}

/// The pace of hands in the air.
fn tick_of(tick: i32) -> i32 {
    tick >> 1
}

/// A folder with marked pages in it, twelve pixels wide.
pub(super) fn folder(art: &mut Art, (x, y): (i32, i32), color: Rgb) {
    art.rect(x + 2, y - 2, 9, 3, 0xf8f4e8);
    art.rect(x + 4, y - 1, 5, 1, 0xe0483c);
    art.rect(x, y, 12, 8, color);
    art.rect(x, y, 5, 1, lit(color, 0.35));
    art.rect(x, y + 7, 12, 1, mix(color, 0x1a0f38, 0.4));
    art.rect(x + 3, y + 3, 6, 1, 0xf8f4e8);
}

/// The color of a letter of a head.
fn ink(look: &Look, letter: u8) -> Option<Rgb> {
    let night = 0x120a28;
    Some(match letter {
        b'h' => look.hair,
        b'H' => mix(look.hair, night, 0.42),
        b'i' => mix(look.hair, 0xffe8c8, 0.38),
        b's' => look.skin,
        b'S' => mix(look.skin, 0x7a2f4a, 0.3),
        b'l' => mix(look.skin, 0xffffff, 0.45),
        b'b' => mix(look.skin, 0xe8506a, 0.34),
        b'B' => mix(look.hair, night, 0.45),
        b'e' => 0x1e1830,
        b'm' => mix(look.skin, 0x7a2030, 0.62),
        b'c' => look.hat,
        b'C' => mix(look.hat, night, 0.4),
        b'n' => look.hat_light,
        b'g' => look.glasses,
        b'G' => look.glass,
        b'w' => look.lens,
        b'k' => look.strap,
        _ => return None,
    })
}

/// The upper body with what is worn on it, `lean` pixels tilted back.
fn torso(art: &mut Art, (x, y): (i32, i32), look: &Look, lean: i32) {
    const WIDTHS: [i32; 10] = [8, 11, 12, 12, 12, 12, 12, 11, 11, 11];
    let top = look.top;
    let dark = mix(top, 0x1a0f38, 0.36);
    let light = mix(top, 0xfff0d8, 0.26);
    let wide = if look.wide { 2 } else { 0 };
    // The left edge of a row: the shoulders lean furthest.
    let edge = |row: i32| x - (lean * (9 - row) + 4) / 9;
    for (row, width) in (0..).zip(WIDTHS) {
        let narrow = [2, 1].get(row as usize).copied().unwrap_or(0);
        let left = edge(row) + narrow - wide / 2;
        art.rect(left, y + row, width + wide, 1, top);
        art.rect(left, y + row, 1, 1, light);
        art.rect(left + width + wide - 3, y + row, 3, 1, dark);
        if row < 2 {
            art.rect(left + wide / 2 + 1, y + row, width - 5, 1, light);
        }
    }
    let white = |color: Rgb, share: f32| mix(color, 0xffffff, share);
    match look.outfit {
        Outfit::Hoodie { cord } => {
            art.rect(edge(0) + 1, y - 1, 10, 2, dark);
            art.rect(edge(0) + 3, y, 6, 1, mix(top, 0x120a28, 0.55));
            art.rect(edge(2) + 5, y + 1, 1, 4, cord);
            art.rect(edge(2) + 8, y + 1, 1, 3, cord);
            art.rect(edge(6) + 3, y + 6, 7, 3, dark);
            art.rect(edge(6) + 3, y + 6, 7, 1, mix(top, 0x120a28, 0.5));
        }
        Outfit::Tee { logo } => {
            if let Some(logo) = logo {
                art.rect(edge(4) + 5, y + 3, 4, 4, logo);
                art.rect(edge(4) + 6, y + 4, 2, 2, 0xffffff);
                art.rect(edge(0) + 4, y, 5, 1, mix(look.skin, 0x7a2f4a, 0.2));
            }
        }
        Outfit::Flannel => {
            for row in 1..10 {
                for column in 0..13 {
                    let (warp, weft) = (column % 4 == 1, row % 3 == 1);
                    if warp || weft {
                        let color = if warp && weft {
                            0x3a1428
                        } else {
                            mix(top, 0x2a1030, 0.45)
                        };
                        art.set(edge(row) + column - 1, y + row, color);
                    }
                }
            }
            art.rect(edge(3) + 6, y, 3, 10, 0xe8e0d0);
            art.rect(edge(3) + 8, y, 1, 10, 0xb8a8a0);
        }
        Outfit::Suspenders { strap } => {
            art.rect(edge(1) + 3, y, 2, 10, strap);
            art.rect(edge(1) + 9, y, 2, 10, strap);
            art.rect(edge(0) + 5, y, 3, 1, 0xb83a3a);
        }
        Outfit::Denim { shirt } => {
            art.rect(edge(1) + 4, y, 6, 10, shirt);
            art.rect(edge(4) + 5, y + 3, 3, 3, 0xe84a8a);
            art.rect(edge(1) + 4, y, 1, 10, white(top, 0.35));
            art.set(edge(4) + 2, y + 4, 0xffe080);
            art.set(edge(5) + 2, y + 6, 0xff6a5a);
        }
        Outfit::Blazer { shirt, badge } => {
            art.rect(edge(0) + 5, y, 4, 2, shirt);
            art.rect(edge(2) + 5, y + 2, 3, 2, shirt);
            art.rect(edge(4) + 6, y + 4, 2, 2, shirt);
            art.line((edge(0) + 4, y), (edge(5) + 6, y + 6), dark, 1);
            art.line((edge(0) + 9, y), (edge(5) + 7, y + 6), dark, 1);
            art.set(edge(7) + 7, y + 8, 0xffe0a0);
            if let Some(badge) = badge {
                art.line((edge(0) + 5, y + 1), (edge(5) + 4, y + 5), badge, 1);
                art.rect(edge(5) + 3, y + 6, 3, 3, 0xf6f4ec);
                art.rect(edge(5) + 3, y + 6, 3, 1, badge);
            }
        }
        Outfit::Vest { shirt, tie } => {
            art.rect(edge(0) + 5, y, 4, 2, shirt);
            art.rect(edge(2) + 6, y + 2, 2, 2, shirt);
            art.rect(edge(1), y + 1, 2, 8, shirt);
            art.rect(edge(1) + 10, y + 1, 2, 8, mix(shirt, 0x1a0f38, 0.3));
            art.rect(edge(0) + 5, y, 1, 2, tie);
            art.rect(edge(0) + 8, y, 1, 2, tie);
            art.rect(edge(0) + 6, y + 1, 2, 1, tie);
            for row in [4, 6, 8] {
                art.rect(edge(row) + 3, y + row, 1, 1, light);
            }
        }
        Outfit::LabCoat { shirt } => {
            art.rect(edge(1) + 5, y, 4, 10, shirt);
            art.line((edge(0) + 4, y), (edge(5) + 5, y + 6), 0xc0c4d4, 1);
            art.rect(edge(6) + 2, y + 5, 3, 1, 0xb0b4c8);
            art.rect(edge(4) + 2, y + 3, 1, 2, 0x3f6ab8);
            art.rect(edge(4) + 4, y + 3, 1, 2, 0xd8433e);
        }
        Outfit::Scarf { scarf } => {
            art.rect(edge(0) + 1, y - 1, 10, 3, scarf);
            art.rect(edge(0) + 1, y - 1, 10, 1, white(scarf, 0.3));
            art.rect(edge(2) + 3, y + 2, 3, 6, scarf);
            art.rect(edge(2) + 3, y + 4, 3, 1, white(scarf, 0.4));
            art.rect(edge(2) + 3, y + 7, 3, 1, white(scarf, 0.4));
        }
        Outfit::Turtleneck => {
            art.rect(edge(0) + 3, y - 2, 7, 3, white(top, 0.14));
            art.rect(edge(0) + 3, y, 7, 1, dark);
            art.rect(edge(4) + 7, y + 3, 1, 2, 0xffd860);
        }
        Outfit::Cardigan { shirt } => {
            art.rect(edge(1) + 5, y, 4, 10, shirt);
            art.rect(edge(1) + 4, y + 1, 1, 9, dark);
            art.set(edge(5) + 9, y + 4, 0x8a5a3c);
            art.set(edge(5) + 9, y + 7, 0x8a5a3c);
        }
        Outfit::Sweater { stripe } => {
            for row in [2, 5, 8] {
                art.rect(edge(row), y + row, 12, 1, stripe);
            }
            art.rect(edge(0) + 3, y, 6, 1, stripe);
        }
        Outfit::Shirt { tie, badge } => {
            art.rect(edge(0) + 4, y, 5, 1, 0xffffff);
            art.rect(edge(2) + 6, y + 1, 2, 7, tie);
            art.rect(edge(2) + 6, y + 1, 1, 7, white(tie, 0.3));
            art.line((edge(0) + 4, y), (edge(5) + 3, y + 5), badge, 1);
            art.rect(edge(5) + 2, y + 6, 3, 3, 0xf6f4ec);
            art.rect(edge(5) + 2, y + 6, 3, 1, badge);
        }
        Outfit::TrackSuit { stripe } => {
            art.rect(edge(0) + 3, y - 1, 7, 2, stripe);
            art.rect(edge(1) + 6, y + 1, 1, 9, stripe);
            art.rect(edge(3) + 8, y + 3, 3, 1, stripe);
        }
        Outfit::Hawaii => {
            for row in 1..10 {
                for column in 0..12 {
                    let flower = noise(column * 7 + row * 13) % 11;
                    if let Some(color) = [0xffd860, 0xff8a6a, 0xf4fff0].get(flower as usize) {
                        art.set(edge(row) + column, y + row, *color);
                    }
                }
            }
            art.rect(edge(0) + 5, y, 3, 3, look.skin);
        }
    }
}

/// The office cat. Its feet stand on the row `y`.
pub(super) fn cat(art: &mut Art, (x, y): (i32, i32), coat: Rgb, asleep: bool, tick: i32) {
    let dark = mix(coat, 0x20123a, 0.38);
    let pink = 0xe08090;
    if asleep {
        let breath = (tick >> 3) % 2;
        art.rect(x + 1, y - 4 - breath, 13, 4 + breath, coat);
        art.rect(x + 3, y - 5 - breath, 9, 1, coat);
        art.rect(x + 10, y - 7, 7, 6, coat);
        art.set(x + 10, y - 8, coat);
        art.set(x + 16, y - 8, coat);
        art.rect(x + 11, y - 4, 2, 1, dark);
        art.rect(x + 14, y - 4, 2, 1, dark);
        art.set(x + 13, y - 3, pink);
        art.rect(x, y - 2, 9, 2, dark);
        art.rect(x + 3, y - 4 - breath, 1, 2, dark);
        art.rect(x + 6, y - 4 - breath, 1, 2, dark);
        return;
    }
    let tail = i32::from((tick >> 2) % 4 >= 2);
    art.rect(x + 1, y - 7, 7, 7, coat);
    art.rect(x + 1, y - 13, 8, 6, coat);
    art.rect(x + 1, y - 15, 2, 2, coat);
    art.rect(x + 7, y - 15, 2, 2, coat);
    art.set(x + 2, y - 14, pink);
    art.set(x + 7, y - 14, pink);
    let eyes = if tick % 47 < 2 { dark } else { 0x2a4a3a };
    art.rect(x + 3, y - 11, 1, 2, eyes);
    art.rect(x + 7, y - 11, 1, 2, eyes);
    art.set(x + 5, y - 9, pink);
    art.rect(x + 3, y - 6, 4, 5, lit(coat, 0.35));
    art.rect(x - 2, y - 2 - tail * 3, 3, 2 + tail * 3, dark);
    art.rect(x - 3, y - 6 - tail * 2, 2, 4, dark);
}
