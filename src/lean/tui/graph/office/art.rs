//! Pictures under construction. A pixel has a color and a material: ordinary
//! things need light to be seen, lamps and screens glow on their own, and
//! people never sink into the dark.

use super::pixmap::Rgb;

/// What `GLOW` and `FIGURE` leave of a pixel is its color.
const COLOR: Rgb = 0xffffff;
const GLOW: Rgb = 1 << 24;
const FIGURE: Rgb = 1 << 25;
/// Nothing was painted here.
const CLEAR: Rgb = Rgb::MAX;

/// A color that needs no light.
pub(super) const fn glow(color: Rgb) -> Rgb {
    color | GLOW
}

/// `share` of `to` in `from`, which keeps its material.
pub(super) fn mix(from: Rgb, to: Rgb, share: f32) -> Rgb {
    let part = |color: Rgb, shift: u32| ((color >> shift) & 0xff) as f32;
    [16, 8, 0].into_iter().fold(from & !COLOR, |mixed, shift| {
        let part = part(from, shift) * (1.0 - share) + part(to, shift) * share;
        mixed | (part.round().clamp(0.0, 255.0) as Rgb) << shift
    })
}

/// A color that steps back behind what matters now.
pub(super) fn faint(color: Rgb) -> Rgb {
    let part = |shift: u32, weight: f32| ((color >> shift) & 0xff) as f32 * weight;
    let grey = (part(16, 0.3) + part(8, 0.59) + part(0, 0.11)) as Rgb;
    mix(mix(color, grey * 0x01_01_01, 0.5), 0x0f1430, 0.52)
}

/// The side of a thing that is turned away from the light.
pub(super) fn shaded(color: Rgb, share: f32) -> Rgb {
    mix(color, 0x120a28, share)
}

/// The edge of a thing that catches the light.
pub(super) fn lit(color: Rgb, share: f32) -> Rgb {
    mix(color, 0xffe8cc, share)
}

/// The same small non-negative number for the same `n`, every time.
pub(super) fn noise(n: i32) -> i32 {
    let hash = n.to_le_bytes().iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    });
    ((hash ^ (hash >> 15)) >> 1) as i32
}

/// The threshold of a pixel in an ordered dither, between 0 and 1.
pub(super) fn dither(x: i32, y: i32) -> f32 {
    const ORDER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    (f32::from(ORDER[((y & 3) * 4 + (x & 3)) as usize]) + 0.5) / 16.0
}

/// Whatever can be painted on. Shapes may hang over the edge.
pub(super) trait Paint {
    fn set(&mut self, x: i32, y: i32, color: Rgb);

    fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        for row in y..y + height {
            for column in x..x + width {
                self.set(column, row, color);
            }
        }
    }

    /// A box: its top edge catches the light, its right and bottom do not.
    fn boxed(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        let dark = mix(color, 0x1a1030, 0.35);
        self.rect(x, y, width, height, color);
        self.rect(x, y, width, 1, mix(color, 0xffe6c0, 0.28));
        self.rect(x + width - 1, y + 1, 1, height - 1, dark);
        self.rect(x, y + height - 1, width, 1, dark);
    }

    fn line(&mut self, from: (i32, i32), to: (i32, i32), color: Rgb, thick: i32) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs()).max(1);
        let along = |distance: i32, step: i32| {
            (distance as f32 * step as f32 / steps as f32 + 0.5).floor() as i32
        };
        for step in 0..=steps {
            let (x, y) = (from.0 + along(dx, step), from.1 + along(dy, step));
            self.rect(x, y, thick, thick, color);
        }
    }

    /// A filled ellipse `rx` and `ry` pixels around its middle.
    fn disc(&mut self, x: i32, y: i32, rx: i32, ry: i32, color: Rgb) {
        let share = |distance: i32, radius: i32| (distance as f32 / (radius as f32 + 0.3)).powi(2);
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                if share(dx, rx) + share(dy, ry) <= 1.0 {
                    self.set(x + dx, y + dy, color);
                }
            }
        }
    }

    /// `share` of the pixels of a rectangle, evenly spread.
    fn mist(&mut self, (x, y): (i32, i32), (width, height): (i32, i32), color: Rgb, share: f32) {
        for row in y..y + height {
            for column in x..x + width {
                if dither(column, row) < share {
                    self.set(column, row, color);
                }
            }
        }
    }

    /// Letter art; a letter without an ink stays clear.
    fn stamp(&mut self, x: i32, y: i32, art: &[&str], ink: impl Fn(u8) -> Option<Rgb>) {
        for (row, line) in (y..).zip(art) {
            for (column, letter) in (x..).zip(line.bytes()) {
                if let Some(color) = ink(letter) {
                    self.set(column, row, color);
                }
            }
        }
    }
}

/// A picture, or the part of a larger one that begins at `origin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Art {
    origin: (i32, i32),
    size: (i32, i32),
    pixels: Vec<Rgb>,
}

impl Paint for Art {
    fn set(&mut self, x: i32, y: i32, color: Rgb) {
        if let Some(index) = self.index(x, y) {
            self.pixels[index] = color;
        }
    }

    fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgb) {
        let left = (x - self.origin.0).clamp(0, self.size.0);
        let right = (x + width - self.origin.0).clamp(left, self.size.0);
        let top = (y - self.origin.1).clamp(0, self.size.1);
        let bottom = (y + height - self.origin.1).clamp(top, self.size.1);
        for row in top..bottom {
            let start = row * self.size.0;
            self.pixels[(start + left) as usize..(start + right) as usize].fill(color);
        }
    }
}

impl Art {
    pub(super) fn new(width: i32, height: i32) -> Self {
        Self::window((0, 0), (width, height))
    }

    pub(super) fn window(origin: (i32, i32), size: (i32, i32)) -> Self {
        let size = (size.0.max(0), size.1.max(0));
        Self {
            origin,
            size,
            pixels: vec![CLEAR; (size.0 * size.1) as usize],
        }
    }

    pub(super) fn width(&self) -> i32 {
        self.size.0
    }

    pub(super) fn height(&self) -> i32 {
        self.size.1
    }

    /// The first column and the column after the last one.
    pub(super) fn columns(&self) -> (i32, i32) {
        (self.origin.0, self.origin.0 + self.size.0)
    }

    /// The first row and the row after the last one.
    pub(super) fn rows(&self) -> (i32, i32) {
        (self.origin.1, self.origin.1 + self.size.1)
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x - self.origin.0, y - self.origin.1);
        ((0..self.size.0).contains(&x) && (0..self.size.1).contains(&y))
            .then_some((y * self.size.0 + x) as usize)
    }

    pub(super) fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        self.index(x, y)
            .map(|index| self.pixels[index])
            .filter(|pixel| *pixel != CLEAR)
            .map(|pixel| pixel & COLOR)
    }

    /// Paints somebody, who stays visible in the dark.
    pub(super) fn put_figure(&mut self, art: &Self, (x, y): (i32, i32), flip: bool) {
        self.lay(art, (x, y), flip, |pixel| {
            if pixel & GLOW == 0 {
                pixel | FIGURE
            } else {
                pixel
            }
        });
    }

    fn lay(&mut self, art: &Self, (x, y): (i32, i32), flip: bool, material: impl Fn(Rgb) -> Rgb) {
        for row in 0..art.size.1 {
            for column in 0..art.size.0 {
                let pixel = art.pixels[(row * art.size.0 + column) as usize];
                if pixel != CLEAR {
                    let column = if flip {
                        art.size.0 - 1 - column
                    } else {
                        column
                    };
                    self.set(x + column, y + row, material(pixel));
                }
            }
        }
    }

    /// Copies the window of `art` that begins at its column `from`.
    pub(super) fn copy(&mut self, art: &Self, from: i32, at: (i32, i32), width: i32) {
        for row in 0..art.size.1 {
            for column in 0..width {
                if let Some(color) = art.get(from + column, row) {
                    self.set(at.0 + column, at.1 + row, color);
                }
            }
        }
    }

    /// The picture under `lights`, in flat steps with a thin dithered edge
    /// between them, never a smooth blur.
    pub(super) fn lit_by(&self, lights: &[Light], room: &Ambience) -> Self {
        let mut falling = vec![room.color; self.pixels.len()];
        for light in lights {
            light.fall(self, &mut falling);
        }
        let pixels = self
            .pixels
            .iter()
            .zip(falling)
            .map(|(&pixel, light)| match pixel {
                CLEAR => CLEAR,
                pixel if pixel & GLOW != 0 => pixel & COLOR,
                pixel => develop(pixel, light, room.figures),
            })
            .collect();
        Self {
            origin: self.origin,
            size: self.size,
            pixels,
        }
    }

    /// The picture as part of the background: less light and less color.
    pub(super) fn faded(mut self) -> Self {
        for pixel in &mut self.pixels {
            if *pixel != CLEAR {
                *pixel = faint(*pixel & COLOR);
            }
        }
        self
    }

    /// The picture as the drawing of something that is only planned.
    pub(super) fn blueprint(&self) -> Self {
        const INKS: [Rgb; 6] = [0x10203c, 0x15294b, 0x1b355f, 0x254a7c, 0x3a6ea6, 0x6fa8d6];
        let brightness = |x: i32, y: i32| {
            let color = self.get(x.max(0), y.max(0)).unwrap_or(0);
            let part = |shift: u32, weight: f32| ((color >> shift) & 0xff) as f32 * weight;
            (part(16, 0.3) + part(8, 0.59) + part(0, 0.11)) / 255.0
        };
        let mut drawing = Self::new(self.size.0, self.size.1);
        for y in 0..self.size.1 {
            for x in 0..self.size.0 {
                if self.get(x, y).is_none() {
                    continue;
                }
                let here = brightness(x, y);
                let edge = (here - brightness(x - 1, y))
                    .abs()
                    .max((here - brightness(x, y - 1)).abs());
                let mut ink = match (edge, here) {
                    (0.16.., _) => 4,
                    (0.09.., _) => 3,
                    (_, ..0.3) => 0,
                    (_, ..0.55) => 1,
                    _ => 2,
                };
                if ink < 2 && (x % 12 == 0 || y % 12 == 6) {
                    ink += 1;
                }
                drawing.set(x, y, INKS[ink]);
            }
        }
        drawing
    }
}

/// The light a room has without any lamp.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ambience {
    pub(super) color: [f32; 3],
    /// How bright the people in it are at least.
    pub(super) figures: f32,
}

/// No surface gets brighter than this, or a white board would burn out.
const GLARE: f32 = 1.12;

fn develop(pixel: Rgb, mut light: [f32; 3], figures: f32) -> Rgb {
    let mean = |light: [f32; 3]| light.iter().sum::<f32>() / 3.0;
    let level = mean(light);
    if level > GLARE {
        light = light.map(|part| part * GLARE / level);
    } else if pixel & FIGURE != 0 && level < figures {
        let more = (figures - level) * 0.8;
        light = [
            light[0] + more * 1.05,
            light[1] + more,
            light[2] + more * 0.98,
        ];
    }
    // The dark is never black: it is the blue of an evening.
    const DARK: [f32; 3] = [27.0, 22.0, 66.0];
    let dark = (0.75 - mean(light)).max(0.0) * 0.42;
    [16, 8, 0]
        .into_iter()
        .enumerate()
        .fold(0, |color, (index, shift)| {
            let part = (((pixel >> shift) & 0xff) as f32 * light[index]).min(255.0);
            let part = part + (DARK[index] - part) * dark;
            color | (part as Rgb) << shift
        })
}

/// One source of light, in pixels of the picture it falls on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Light {
    at: (f32, f32),
    reach: (f32, f32),
    /// Half the width of the beam at its source, and how much it widens.
    beam: Option<(f32, f32)>,
    color: [f32; 3],
    power: f32,
}

impl Light {
    /// Light that goes everywhere, as far as `reach`.
    pub(super) fn round(at: (i32, i32), reach: (i32, i32), color: [f32; 3], power: f32) -> Self {
        Self {
            at: (at.0 as f32, at.1 as f32),
            reach: (reach.0 as f32, reach.1 as f32),
            beam: None,
            color,
            power,
        }
    }

    /// Light that falls down in a cone, as from under a lampshade.
    pub(super) fn beam(
        at: (i32, i32),
        reach: i32,
        beam: (f32, f32),
        color: [f32; 3],
        power: f32,
    ) -> Self {
        Self {
            beam: Some(beam),
            ..Self::round(at, (0, reach), color, power)
        }
    }

    pub(super) fn dimmed(self, share: f32) -> Self {
        Self {
            power: self.power * share,
            ..self
        }
    }

    fn fall(&self, art: &Art, falling: &mut [[f32; 3]]) {
        const STEPS: f32 = 5.0;
        let (x, y) = self.at;
        let half = self
            .beam
            .map_or(self.reach.0, |(base, spread)| base + self.reach.1 * spread);
        let above = if self.beam.is_some() {
            0.0
        } else {
            self.reach.1
        };
        let columns = ((x - half).floor() as i32).max(0)..((x + half).ceil() as i32 + 1);
        let rows = ((y - above).floor() as i32).max(0)..((y + self.reach.1).ceil() as i32 + 1);
        for row in rows.start..rows.end.min(art.size.1) {
            for column in columns.start..columns.end.min(art.size.0) {
                let strength = self.strength(column as f32 - x, row as f32 - y);
                if strength <= 0.0 {
                    continue;
                }
                let edge = (dither(column, row) - 0.5) * 0.34 + 0.5;
                let strength = (strength * STEPS + edge).floor() / STEPS * self.power;
                if strength > 0.0 {
                    let light = &mut falling[(row * art.size.0 + column) as usize];
                    for (sum, part) in light.iter_mut().zip(self.color) {
                        *sum += part * strength;
                    }
                }
            }
        }
    }

    fn strength(&self, dx: f32, dy: f32) -> f32 {
        match self.beam {
            Some((base, spread)) => {
                let inside = 1.0 - dx.abs() / (base + dy * spread);
                (inside * 2.4).min(1.0) * (1.0 - dy / self.reach.1)
            }
            None => 1.0 - (dx / self.reach.0).hypot(dy / self.reach.1),
        }
    }
}

/// Numbers in a fixed order: the same room every time it is painted.
pub(super) struct Dice(u32);

impl Dice {
    pub(super) fn new(seed: i32) -> Self {
        Self(seed as u32)
    }

    /// At least 0 and below 1.
    pub(super) fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 15)).wrapping_mul(mixed | 1);
        mixed ^= mixed.wrapping_add((mixed ^ (mixed >> 7)).wrapping_mul(mixed | 61));
        ((mixed ^ (mixed >> 14)) >> 8) as f32 / 16_777_216.0
    }

    /// A number below `sides`.
    pub(super) fn below(&mut self, sides: i32) -> i32 {
        (self.roll() * sides as f32) as i32
    }
}
