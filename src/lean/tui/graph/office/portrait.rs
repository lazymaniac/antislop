//! The person behind a card, close up, for the menu of what can be done.

use super::art::{Art, Paint, dither, mix};
use super::brief::Brief;
use super::people::{Person, Pose};
use super::pixmap::dot;
use super::*;

/// Who works on a card and how they are doing.
pub(in crate::lean::tui) struct Resident {
    pub(in crate::lean::tui) role: &'static str,
    pub(in crate::lean::tui) model: Option<String>,
    pub(in crate::lean::tui) state: String,
    pub(in crate::lean::tui) progress: String,
    pub(in crate::lean::tui) speech: Vec<String>,
    /// The signal color of the state.
    pub(in crate::lean::tui) signal: Color,
    condition: State,
    attention: Attention,
    look: &'static cast::Look,
}

/// The person working on `unit`, with what they say at `tick`.
pub(in crate::lean::tui) fn resident(
    view: &View,
    units: &[WorkUnit],
    unit: &WorkUnit,
    theme: &Theme,
    tick: u64,
) -> Resident {
    let brief = Brief::new(view, unit);
    let (sign, state) = brief.standing(theme);
    let progress = [brief.history(), brief.result()];
    let progress: Vec<_> = progress
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let tenants = jobs::tenants(view, units, house_seed(view) as usize % 10);
    let look = tenants
        .get(unit.card.as_str())
        .map_or(&cast::LEAD, |(_, look)| *look);
    Resident {
        role: brief.job.title(),
        model: brief.model(),
        state: format!("{sign} {state}"),
        progress: progress.join(" · "),
        speech: talk::speech(&brief, tick),
        signal: color(colors::signal(brief.attention())),
        condition: brief.state,
        attention: brief.attention(),
        look,
    }
}

/// The size of the picture of the reception in cells.
pub(in crate::lean::tui) const RECEPTIONIST: (u16, u16) = (15, 7);

/// Whoever sits at the reception, turned to the user.
pub(in crate::lean::tui) fn receptionist(
    area: Rect,
    buffer: &mut Buffer,
    theme: &Theme,
    tick: u64,
) {
    let (width, height) = (i32::from(RECEPTIONIST.0) * 2, i32::from(RECEPTIONIST.1) * 4);
    let tick = small(tick);
    let mut picture = Art::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let far = ((x - 12) as f32 / 22.0).hypot((y - 8) as f32 / 20.0);
            let step = ((1.0 - far) * 4.0 + dither(x, y) * 0.5).floor().max(0.0) / 4.0;
            picture.set(x, y, mix(0x2c4a5a, 0xa4dfcc, step * 0.4));
        }
    }
    let pose = if tick % 90 < 50 {
        Pose::Talk
    } else {
        Pose::Stand
    };
    Person::new(&cast::PROJECT_MANAGER, pose, tick).stand(&mut picture, 7, 36);
    picture.rect(0, height - 5, width, 2, 0xffe4c0);
    picture.rect(0, height - 3, width, 3, 0xc8845c);
    show(&picture, area, (RECEPTIONIST, Pixels::of(theme)), buffer);
}

/// Puts `picture`, `size` cells large and drawn in `pixels`, into `area`.
fn show(picture: &Art, area: Rect, (size, pixels): ((u16, u16), Pixels), buffer: &mut Buffer) {
    for y in 0..area.height.min(size.1) {
        for x in 0..area.width.min(size.0) {
            let cell = (usize::from(x), usize::from(y));
            let dot = dot(cell, pixels, |x, y| {
                picture.get(x as i32, y as i32).unwrap_or(colors::NIGHT)
            });
            if let Some(cell) = buffer.cell_mut((area.x + x, area.y + y)) {
                cell.set_char(dot.glyph).set_style(style(dot.fg, dot.bg));
            }
        }
    }
}

impl Resident {
    /// The size of the picture in cells, where there is place for it.
    pub(in crate::lean::tui) const SIZE: (u16, u16) = (30, 14);

    /// Paints the person in the middle of `area`, at twice the size they have
    /// in their room and as far down as it goes.
    pub(in crate::lean::tui) fn draw(
        &self,
        area: Rect,
        buffer: &mut Buffer,
        theme: &Theme,
        tick: u64,
    ) {
        let size = (area.width, area.height.min(Self::SIZE.1));
        let (width, height) = (i32::from(size.0) * 2, i32::from(size.1) * 4);
        let middle = width / 2;
        let tick = small(tick);
        let mut picture = Art::new(width, height);
        let signal = colors::signal(self.attention);
        let wall = match self.condition {
            State::Asking => 0x7a5a2c,
            State::Failed => 0x6a2434,
            State::Done => 0x2c5a4a,
            State::Waiting | State::Planned => 0x2c3458,
            State::Working | State::Reviewing | State::Shared => 0x3a4a86,
        };
        let glare = mix(signal, 0xffffff, 0.2);
        for y in 0..height {
            for x in 0..width {
                let far = ((x - middle + 6) as f32 / 44.0).hypot((y - 22) as f32 / 40.0);
                let step = ((1.0 - far) * 4.0 + dither(x, y) * 0.5).floor().max(0.0) / 4.0;
                picture.set(x, y, mix(wall, glare, step * 0.38));
            }
        }
        let pose = match self.condition {
            State::Asking => Pose::Wave,
            State::Failed => Pose::Panic,
            State::Working | State::Reviewing if tick % 60 < 40 => Pose::Talk,
            State::Done => Pose::Sip,
            _ => Pose::Stand,
        };
        let left = middle / 2 - 6;
        let mut person = Art::window((-left, 0), (middle, height / 2));
        Person::new(self.look, pose, tick).stand(&mut person, 0, 36);
        for y in 0..height / 2 {
            for x in 0..middle {
                if let Some(color) = person.get(x - left, y) {
                    picture.rect(x * 2, y * 2, 2, 2, color);
                }
            }
        }
        show(&picture, area, (size, Pixels::of(theme)), buffer);
    }
}
