//! Who a panel is about, in the look of the office: a picture and a plate
//! with the role and the state.

use super::*;
use crate::lean::tui::graph::{Resident, resident};
use crate::lean::tui::work_units::WorkUnit;
use unicode_width::UnicodeWidthStr;

/// Below this many rows a picture ends above the chin.
const LOWEST: u16 = 9;

/// The rows of the picture where `free` rows have nothing else on them.
pub(super) fn portrait_height(free: u16) -> u16 {
    let rows = free.min(Resident::SIZE.1);
    if rows < LOWEST { 0 } else { rows }
}

/// The rows of the picture for the inspector, which shows messages below it.
pub(super) fn inspector_height(rows: u16) -> u16 {
    portrait_height(rows.saturating_sub(INSPECTOR_TEXT))
}

/// The rows that the text of the inspector needs in any case.
const INSPECTOR_TEXT: u16 = 18;

/// Draws whoever works on `unit` into `area`, with the plate in its last row.
pub(super) fn draw_portrait(
    frame: &mut Frame,
    area: Rect,
    (view, units, unit): (&View, &[WorkUnit], &WorkUnit),
    (theme, tick): (&Theme, u64),
) {
    let Some(rows) = area.height.checked_sub(1).filter(|rows| *rows > 0) else {
        return;
    };
    let person = resident(view, units, unit, theme, tick);
    let picture = Rect {
        height: rows,
        ..area
    };
    person.draw(picture, frame.buffer_mut(), theme, tick);
    let width = usize::from(area.width);
    let plate = theme.fit(&format!(" {} ", person.role), width);
    let room = width.saturating_sub(plate.width() + 1);
    let state = theme.fit(&person.state, room);
    let line = Line::from(vec![
        Span::styled(
            plate,
            theme
                .button()
                .bg(person.signal)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(state, Style::default().fg(person.signal)),
    ]);
    let row = Rect::new(area.x, area.y + rows, area.width, 1);
    frame.render_widget(Paragraph::new(line), row);
}
