//! The review screen: a header, the scope step or a tab, and one footer row
//! that a waiting decision takes over.

mod coverage;
mod detail;
mod empty;
mod findings;
mod fix;
mod footer;
mod header;
mod list;
mod menu;
mod preview;
mod row;
mod rows;
mod scope;
mod text;

use super::super::graph::Scenery;
use super::super::input_owner::{InputKind, InputOwner};
use super::super::review::{Held, ReviewScreen, Tab};
use super::super::*;
use super::chrome::{LONG_BADGE_FROM, attention_badge};
use super::clear_of_mode_badge;
use super::direction::{Head, paint_head_line};
use super::key_row::Pressed;
use crate::lean::tui::theme::Theme;
use coverage::draw_coverage;
use findings::draw_findings;
use fix::draw_fix;
use footer::draw_footer;
use header::{draw_header, top_row};
use ratatui::layout::Margin;
pub(super) use row::mark_style;
pub(super) use rows::count;
use rows::{Rows, Scroll};
use text::wrapped;
pub(super) use text::{cursor_style, marker, padded};

/// Narrower than this, the long attention badge would cut the header's scope.
const WIDE_HEADER: u16 = 100;
/// Narrower than this, a badge takes the whole header row.
const BADGE_ROW_BELOW: u16 = 24;
/// Below this size the tab row and the list's status line give their rows to
/// the content.
const TAB_ROW_FROM: (u16, u16) = (40, 10);

/// From one of these sizes the content gets margins, cards and free rows: a
/// usual terminal, and a phone held upright.
const ROOMY_FROM: [(u16, u16); 2] = [(72, 20), (40, 28)];

/// Whether a terminal of this size has room for those rows.
fn tall(size: Rect) -> bool {
    size.width >= TAB_ROW_FROM.0 && size.height >= TAB_ROW_FROM.1
}

/// Whether there is room for cards and free rows.
pub(super) fn roomy(size: Rect) -> bool {
    let fits = |(width, height)| size.width >= width && size.height >= height;
    ROOMY_FROM.into_iter().any(fits)
}

/// Who else needs the user, or takes the keys, while the screen shows.
#[derive(Clone, Copy)]
struct Around<'a> {
    /// The decision that waits, which takes the footer's row.
    head: Option<&'a Head>,
    /// The screen owns the keys, so a focused field shows its cursor.
    keys: bool,
    /// It came back by itself and waits for a first move.
    held: bool,
    /// The session is paused.
    paused: bool,
}

/// Draws the screen over the whole frame; false while it is hidden.
pub(super) fn draw_review(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&Head>,
) -> bool {
    if !app.review_visible() {
        return false;
    }
    let around = around(app, head);
    let [top, middle, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let top = beside_badge(app, frame, top, theme);
    app.note_waiting_fixes();
    let Some(screen) = app.review.as_mut() else {
        return false;
    };
    draw_header(frame, top, screen, around.paused, theme);
    // Either the notice or a reply's hint may be the newer one, so both show.
    let reasons = [app.notice.as_deref(), screen.hint.as_deref()];
    let rest = draw_hint(frame, middle, reasons, theme);
    draw_content(frame, rest, screen, theme, around.keys);
    let screen = (&*screen, &mut app.scenery);
    app.chrome_keys = draw_bottom(frame, bottom, screen, theme, around);
    selectable(app, rest);
    true
}

fn around<'a>(app: &mut App, head: Option<&'a Head>) -> Around<'a> {
    Around {
        head,
        keys: app.input_owner(InputKind::Key) == InputOwner::Review,
        held: app.is_held(InputOwner::Review),
        paused: app.view.paused,
    }
}

fn draw_bottom(
    frame: &mut Frame,
    row: Rect,
    screen: (&ReviewScreen, &mut Scenery),
    theme: &Theme,
    around: Around<'_>,
) -> Vec<Pressed> {
    match around.head {
        Some(head) => {
            paint_head_line(frame, row, head, theme);
            Vec::new()
        }
        None => {
            let row = clear_of_mode_badge(row, frame.area());
            draw_footer(frame, row, screen, theme, around)
        }
    }
}

/// Puts the attention badge at the right end of the header and returns what is
/// left of the row. A narrow header keeps its words while nothing waits.
fn beside_badge(app: &mut App, frame: &mut Frame, row: Rect, theme: &Theme) -> Rect {
    if row.width < LONG_BADGE_FROM && app.attention_queue().quiet() {
        return row;
    }
    let width = if row.width < WIDE_HEADER {
        row.width.min(LONG_BADGE_FROM - 1)
    } else {
        row.width
    };
    let end = Rect::new(row.right() - width, row.y, width, 1);
    let badge = attention_badge(frame, end, app, theme);
    let left = if row.width < BADGE_ROW_BELOW {
        0
    } else {
        badge.x.saturating_sub(row.x + 1)
    };
    Rect { width: left, ..row }
}

/// What the pointer can select.
fn selectable(app: &mut App, area: Rect) {
    app.text_area = Some(area);
    app.text_origin = 0;
}

fn draw_content(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    theme: &Theme,
    keys: bool,
) {
    screen.hits.clear();
    if screen.on_scope_step() {
        return scope::draw(frame, below_header(frame.area(), area), screen, theme, keys);
    }
    // The lists have no panel of their own.
    frame.buffer_mut().set_style(area, theme.overlay());
    let rest = draw_tabs(frame, area, screen, theme);
    let rest = match roomy(frame.area()) {
        true => rest.inner(Margin::new(1, 0)),
        false => rest,
    };
    match screen.tab {
        Tab::Findings => draw_findings(frame, rest, screen, theme, keys),
        Tab::Coverage => draw_coverage(frame, rest, screen, theme, keys),
        Tab::Fix => draw_fix(frame, rest, screen, theme),
    }
}

/// Leaves a row free under the header where there is room.
fn below_header(size: Rect, area: Rect) -> Rect {
    let free = u16::from(roomy(size)).min(area.height);
    Rect {
        y: area.y + free,
        height: area.height - free,
        ..area
    }
}

/// The tab row, where there is room for it; returns what is left below it.
fn draw_tabs(frame: &mut Frame, area: Rect, screen: &mut ReviewScreen, theme: &Theme) -> Rect {
    let Held::Review(review) = &screen.held else {
        return area;
    };
    if !tall(frame.area()) {
        return area;
    }
    let mut rows = Rows::new(area.width);
    rows.push(top_row(screen, review, rows.width, theme));
    let [top, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    frame.buffer_mut().set_style(top, theme.tab_strip());
    let fixed = Scroll {
        top: &mut 0,
        follow: false,
    };
    rows.show(frame, top, &mut screen.hits, fixed, false);
    below_header(frame.area(), rest)
}

/// Why the last key, command or request did nothing stays above the footer.
fn draw_hint(frame: &mut Frame, area: Rect, reasons: [Option<&str>; 2], theme: &Theme) -> Rect {
    let reasons: Vec<&str> = reasons.into_iter().flatten().collect();
    if reasons.is_empty() || area.height <= 1 {
        return area;
    }
    let text = theme.clean(&reasons.join("\n"));
    let lines = wrapped(&text, area.width);
    let height = (lines.len() as u16).min(area.height - 1);
    let [rest, bottom] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(height)]).areas(area);
    frame.render_widget(Paragraph::new(lines).style(theme.warning()), bottom);
    rest
}
