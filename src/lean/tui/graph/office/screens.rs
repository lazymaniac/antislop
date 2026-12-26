//! What a computer shows: the work its owner does right now.

use super::art::{Art, Paint, glow, noise};
use super::pixmap::Rgb;

/// The work on a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Act {
    Edit,
    Think,
    Run,
    Read,
    Search,
    Browse,
    Diff,
    Plan,
    Talk,
    Fail,
    Passed,
    /// Nobody works: a screen saver.
    Idle,
}

impl Act {
    #[cfg(test)]
    pub(super) const ALL: [Self; 12] = [
        Self::Edit,
        Self::Think,
        Self::Run,
        Self::Read,
        Self::Search,
        Self::Browse,
        Self::Diff,
        Self::Plan,
        Self::Talk,
        Self::Fail,
        Self::Passed,
        Self::Idle,
    ];
}

/// The colors of code.
const CODE: [Rgb; 5] = [0xff8fb8, 0x7fe0ff, 0xffd87a, 0x9af0b0, 0xc8a8ff];
const GREEN: Rgb = 0x5fe08a;

struct Screen<'a> {
    art: &'a mut Art,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    tick: i32,
    seed: i32,
}

pub(super) fn show(
    art: &mut Art,
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    act: Act,
    tick: i32,
    seed: i32,
) {
    let mut screen = Screen {
        art,
        x,
        y,
        width,
        height,
        tick,
        seed,
    };
    match act {
        Act::Edit => screen.editor(true),
        Act::Think => screen.editor(false),
        Act::Run => screen.checks(),
        Act::Read => screen.document(),
        Act::Search => screen.search(),
        Act::Browse => screen.website(),
        Act::Diff => screen.diff(),
        Act::Plan => screen.plan(),
        Act::Fail => screen.alarm(),
        Act::Passed => screen.passed(),
        Act::Talk | Act::Idle => screen.saver(),
    }
}

impl Screen<'_> {
    /// A glowing bar, relative to the screen.
    fn bar(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        self.art
            .rect(self.x + x, self.y + y, width, height, glow(color));
    }

    fn fill(&mut self, color: Rgb) {
        self.bar(0, 0, self.width, self.height, color);
    }

    fn random(&self, n: i32) -> i32 {
        noise(self.seed * 131 + n)
    }

    /// Code, with a cursor; `typing` writes the line under it.
    fn editor(&mut self, typing: bool) {
        let (width, height, tick) = (self.width, self.height, self.tick);
        self.fill(0x16244a);
        self.bar(0, 0, width, 2, 0x2a3f78);
        self.bar(1, 0, 5, 2, 0x4a68b0);
        self.bar(0, 2, 2, height - 2, 0x1e3260);
        let rows = (height - 3) / 2;
        let current = rows / 2;
        let scrolled = if typing { tick / 22 } else { 0 };
        self.bar(2, 3 + current * 2, width - 2, 1, 0x2c4a8c);
        for row in 0..rows {
            let n = self.random((row + scrolled) % 23);
            let indent = n % 3 * 2;
            let long = (width - 5 - indent).min(4 + (n >> 3) % (width - 6));
            let first = (long / 2).max(2);
            let typed = if typing && row == current {
                long.min(tick % 22)
            } else {
                long
            };
            let y = 3 + row * 2;
            let color = |shift: i32| CODE[((n >> shift) % 5) as usize];
            self.bar(3 + indent, y, typed.min(first), 1, color(7));
            if typed > first + 1 {
                self.bar(4 + indent + first, y, typed - first - 1, 1, color(10));
            }
            if row == current && (tick >> 2) % 2 == 1 {
                self.bar(4 + indent + typed, y, 1, 1, 0xffffff);
            }
        }
    }

    /// Checks turning green one after another, and how far they are.
    fn checks(&mut self) {
        let (width, height) = (self.width, self.height);
        self.fill(0x0e1c26);
        self.bar(0, 0, width, 1, 0x2a4452);
        let total = (width - 2) / 3 * ((height - 5) / 3);
        let done = self.tick / 3 % (total + 14);
        let places = (2..height - 4)
            .step_by(3)
            .flat_map(|y| (1..width - 2).step_by(3).map(move |x| (x, y)));
        for (index, (x, y)) in (0..).zip(places) {
            let color = match index.cmp(&done) {
                std::cmp::Ordering::Less if self.random(index) % 13 == 0 => 0xff6a5f,
                std::cmp::Ordering::Less => GREEN,
                std::cmp::Ordering::Equal => 0xffd87a,
                std::cmp::Ordering::Greater => 0x24404a,
            };
            self.bar(x, y, 2, 2, color);
        }
        self.bar(1, height - 3, width - 2, 2, 0x24404a);
        let share = (width - 2) * done.min(total) / total.max(1);
        self.bar(1, height - 3, share, 2, GREEN);
    }

    /// A page with the line being read marked.
    fn document(&mut self) {
        let (width, rows) = (self.width, (self.height - 3) / 2);
        self.fill(0xe4e8f4);
        self.bar(0, 0, width, 2, 0x9aa8d0);
        let marked = (self.tick >> 3) % rows;
        for row in 0..rows {
            let n = self.random(row + (self.tick >> 7));
            let y = 3 + row * 2;
            if row == marked {
                self.bar(1, y, width - 2, 1, 0xffe070);
            } else {
                let color = if n % 5 == 0 { 0x4c62b0 } else { 0x8088a8 };
                self.bar(2, y, 3 + n % (width - 6), 1, color);
            }
        }
    }

    fn search(&mut self) {
        let (width, rows) = (self.width, (self.height - 5) / 2);
        self.fill(0x1c2450);
        self.bar(1, 1, width - 2, 3, 0x3a4a90);
        self.bar(2, 2, (self.tick >> 2) % (width - 6) + 1, 1, 0xffffff);
        let found = (self.tick >> 2) % rows.max(1);
        for row in 0..rows {
            let long = 3 + self.random(row) % (width - 9);
            let (dot, text) = if row == found {
                (0xffd87a, 0xffffff)
            } else {
                (0x5a6ab0, 0x5a6ab0)
            };
            self.bar(2, 5 + row * 2, 2, 1, dot);
            self.bar(5, 5 + row * 2, long, 1, text);
        }
    }

    fn website(&mut self) {
        let (width, height, half) = (self.width, self.height, self.width / 2);
        self.fill(0xf0f2f8);
        self.bar(0, 0, width, 2, 0xc0c8e0);
        for (x, color) in [(1, 0xff6a5f), (3, 0xffd060), (5, GREEN)] {
            self.bar(x, 0, 1, 1, color);
        }
        self.bar(1, 3, half - 1, height - 5, 0x7fb0f0);
        self.art.disc(self.x + 4, self.y + 5, 1, 1, glow(0xfff0a0));
        self.bar(1, height - 5, half - 1, 3, 0x5fb070);
        for row in 0..(height - 5) / 2 {
            let long = 3 + self.random(row) % (half - 4).max(1);
            self.bar(half + 1, 3 + row * 2, long, 1, 0x8088a8);
        }
    }

    /// Two versions side by side.
    fn diff(&mut self) {
        let (width, height, half) = (self.width, self.height, self.width / 2);
        self.fill(0x16203e);
        self.bar(0, 0, width, 1, 0x3a4a80);
        for row in 0..(height - 2) / 2 {
            let n = self.random((row + (self.tick >> 4)) % 17);
            let y = 2 + row * 2;
            let (old, new) = (n % 4 == 0, n % 4 < 2);
            let side = |marked: bool, color: Rgb| if marked { color } else { 0x22305c };
            let text = |marked: bool, color: Rgb| if marked { color } else { 0x7a88c0 };
            self.bar(1, y, half - 2, 1, side(old, 0x7a2f48));
            self.bar(half + 1, y, half - 2, 1, side(new, 0x2a7a54));
            self.bar(2, y, 2 + n % (half - 4), 1, text(old, 0xff8a90));
            self.bar(
                half + 2,
                y,
                2 + (n >> 4) % (half - 4),
                1,
                text(new, 0x8af0b0),
            );
        }
        self.bar(half, 1, 1, height - 1, 0x3a4a80);
    }

    /// Three columns of cards, one of them on its way.
    fn plan(&mut self) {
        let column = self.width / 3;
        self.fill(0x24305c);
        for (index, (head, card)) in (0..).zip([
            (0x8a98d8, 0x5a6ab0),
            (0xffd87a, 0xe8b050),
            (GREEN, 0x3f9a68),
        ]) {
            let x = 1 + index * column;
            self.bar(x, 1, column - 1, 1, head);
            let cards = if index == 1 { 1 } else { (self.height - 6) / 3 };
            for row in 0..cards {
                self.bar(x, 3 + row * 3, column - 1, 2, card);
            }
        }
        let moved = (self.tick >> 1) % 40;
        if moved < column {
            self.bar(1 + moved, self.height - 4, column - 1, 2, 0xffffff);
        }
    }

    fn alarm(&mut self) {
        let flash = (self.tick >> 2) % 2 == 1;
        self.fill(if flash { 0x8a1c30 } else { 0x5a1428 });
        let middle = self.width / 2 - 1;
        self.bar(middle, 2, 2, self.height - 7, 0xffd0c0);
        self.bar(middle, self.height - 4, 2, 2, 0xffd0c0);
    }

    fn passed(&mut self) {
        self.fill(0x14363a);
        let x = self.x + self.width / 2 - 3;
        let y = self.y + self.height / 2 - 1;
        self.art.line((x, y + 1), (x + 2, y + 3), glow(GREEN), 1);
        self.art
            .line((x + 2, y + 3), (x + 6, y - 1), glow(GREEN), 1);
        self.art.line((x, y + 2), (x + 2, y + 4), glow(0x3aa868), 1);
    }

    /// A window that wanders from edge to edge.
    fn saver(&mut self) {
        let bounce = |way: f32, room: i32| {
            let room = room.max(1) as f32;
            (way % (2.0 * room) - room).abs() as i32
        };
        let (across, down) = (self.width - 6, self.height - 4);
        let way = self.tick as f32 * 0.7;
        let (x, y) = (bounce(way, across), bounce(way * 0.6, down));
        self.fill(0x101834);
        let color = CODE[(way / across.max(1) as f32) as usize % 4];
        self.bar(x, y, 6, 3, color);
        self.bar(x + 1, y + 1, 4, 1, 0x101834);
    }
}
