//! The evening behind the building, which is behind the rest of the screen too.

use super::art::{Art, Paint, dither, mix, noise};
use super::pixmap::Rgb;

/// The evening from its top down to the horizon.
pub(super) const SKY: [Rgb; 7] = [
    0x090c22, 0x0e1232, 0x171740, 0x231d4a, 0x33254f, 0x482f4e, 0x5e3f4c,
];

/// A sky of `width` by `height` pixels; above and beside that it goes on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sky {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) tick: i32,
    /// Another one in another session.
    pub(super) seed: i32,
}

impl Sky {
    pub(super) fn paint(&self, art: &mut Art) {
        let (first, last) = art.rows();
        let (from, to) = art.columns();
        for y in first..last {
            let (shade, part) = self.shade(y);
            for x in from..to {
                let next = part > dither(x, y) * 0.3 + 0.35;
                art.set(x, y, SKY[(shade + usize::from(next)).min(6)]);
            }
        }
        self.stars(art);
        self.clouds(art);
    }

    /// The color of row `y` where it has to be even, as behind words.
    pub(super) fn plain(&self, y: i32) -> Rgb {
        let (shade, part) = self.shade(y);
        SKY[(shade + usize::from(part > 0.5)).min(6)]
    }

    /// The shade of row `y` and how far it is on the way to the next one.
    fn shade(&self, y: i32) -> (usize, f32) {
        let depth = (y as f32 / self.height.max(1) as f32).clamp(0.0, 0.999) * 6.0;
        (depth as usize, depth.fract())
    }

    /// The same small number for the same thing in this session.
    pub(super) fn chance(&self, thing: i32) -> i32 {
        noise(self.seed ^ thing.wrapping_mul(7919))
    }

    /// At most one star in each square of the sky.
    fn stars(&self, art: &mut Art) {
        const SQUARE: i32 = 18;
        let ((from, to), (first, last)) = (art.columns(), art.rows());
        for row in first.div_euclid(SQUARE)..=last.div_euclid(SQUARE) {
            for column in from.div_euclid(SQUARE)..=to.div_euclid(SQUARE) {
                let chance = self.chance(row * 1009 + column);
                let twinkles = (chance + (self.tick >> 3)) % 17 == 0;
                if chance % 3 == 0 && !twinkles {
                    let x = column * SQUARE + chance / 3 % SQUARE;
                    let y = row * SQUARE + chance / 61 % SQUARE;
                    art.set(
                        x,
                        y,
                        [0x3c4470, 0x59628e, 0x8d96bc][(chance / 7 % 3) as usize],
                    );
                }
            }
        }
    }

    fn clouds(&self, art: &mut Art) {
        const BAND: i32 = 34;
        let (first, last) = art.rows();
        let way = self.width + 80;
        for band in (first / BAND).max(0)..=last / BAND {
            let chance = self.chance(band + 500);
            let drift = self.tick * (1 + band % 3) / 9;
            let x = (chance % way + drift) % way - 60;
            let y = band * BAND + chance / 11 % 20;
            let width = 18 + band % 4 * 7;
            let sky = SKY[(y * 6 / self.height.max(1)).clamp(0, 6) as usize];
            let color = mix(sky, 0xc8b0e0, 0.12);
            art.rect(x, y, width, 2, color);
            art.rect(x + 4, y - 2, width - 10, 2, color);
            art.rect(x + 3, y + 2, width - 8, 1, mix(color, SKY[0], 0.3));
        }
    }
}
