//! The office look of a work card: persona selection and painting of the
//! pixel-art sprite from `office`. Used only when the theme allows it.
use super::office::{self, Look, Mood, Persona};
use super::*;
use ratatui::style::Color;

/// Card columns taken by the sprite and the gap after it.
pub(super) const SPRITE_COLUMNS: u16 = office::SPRITE_W as u16 + 1;
/// Narrower or shorter cards cannot hold the sprite and a readable summary.
pub(super) const MIN_CARD_WIDTH: u16 = 30;
pub(super) const MIN_CARD_HEIGHT: u16 = 8;
/// UI ticks per animation frame and per quip.
const TICKS_PER_FRAME: u64 = 5;
const TICKS_PER_QUIP: u64 = 40;

/// Who sits at the desk: the look follows the active stage's role, the mood
/// follows the unit's health.
pub(super) fn persona(
    view: &View,
    stage: &str,
    health: Health,
    round: u64,
    notes: usize,
) -> Persona {
    let kind = stage.split_once(':').map_or(stage, |(kind, _)| kind);
    let look = match kind {
        "reviewer" => Look::Reviewer,
        "worker" => Look::Worker,
        "plan_reviewer" | "plan-reviewer" | "auditor" => Look::Auditor,
        kind if kind == crate::lean::PLANNER => Look::Planner,
        kind if kind == ORCHESTRATOR => Look::Orchestrator,
        _ => Look::Worker,
    };
    let mood = match health {
        Health::Working if view.paused => Mood::Paused,
        Health::Working if matches!(look, Look::Reviewer | Look::Auditor) => Mood::Review,
        Health::Working => Mood::Working,
        Health::Waiting => Mood::Blocked,
        Health::Problem => Mood::Failed,
        Health::Done => Mood::Done,
        Health::Idle => Mood::Idle,
    };
    let round = round.max(1);
    Persona {
        look,
        mood,
        round,
        notes,
        tired: round >= 3,
        seed: stage
            .bytes()
            .fold(7u64, |hash, byte| hash.wrapping_mul(31) ^ u64::from(byte)),
    }
}

/// Paints the sprite with its top-left corner at `(x, y)`, two pixels per
/// cell, as many rows as the card has room for.
pub(super) fn paint(
    canvas: &mut Canvas,
    (x, y): (u16, u16),
    rows: usize,
    persona: &Persona,
    tick: u64,
    background: Color,
) {
    let sprite = office::sprite(persona, (tick / TICKS_PER_FRAME % 2) as u8);
    let pixel = |px: office::Px| px.map_or(background, |(r, g, b)| Color::Rgb(r, g, b));
    for (row, pair) in sprite
        .chunks(2)
        .take(rows.min(office::SPRITE_ROWS))
        .enumerate()
    {
        for (column, (top, bottom)) in pair[0].iter().zip(&pair[1]).enumerate() {
            let style = Style::default().fg(pixel(*top)).bg(pixel(*bottom));
            canvas.put(x + column as u16, y + row as u16, '▀', style);
        }
    }
}

/// The current office one-liner; changes every few seconds.
pub(super) fn quip(persona: &Persona, tick: u64) -> &'static str {
    let quips = office::quips(persona.mood);
    quips[(tick / TICKS_PER_QUIP).wrapping_add(persona.seed) as usize % quips.len()]
}
