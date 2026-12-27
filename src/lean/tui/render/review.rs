//! The review screen: a header, the scope step or a tab, and one footer row
//! that a waiting decision takes over.

mod preview;
mod rows;
mod scope;

use super::super::app::jump_guard::move_hint;
use super::super::input_owner::{InputKind, InputOwner};
use super::super::review::{Held, Hit, ReviewInfo, ReviewScreen, Tab};
use super::super::view::{fit_hint, wrap};
use super::super::*;
use super::chrome::{LONG_BADGE_FROM, attention_badge};
use super::direction::{Head, paint_head_line};
use crate::lean::store::ReviewState;
use crate::lean::tui::theme::Theme;
pub(super) use rows::count;
use rows::{Row, Rows};
use unicode_width::UnicodeWidthStr;

/// Narrower than this, the long attention badge would cut the header's scope.
const WIDE_HEADER: u16 = 100;
/// Narrower than this, a badge takes the whole header row.
const BADGE_ROW_BELOW: u16 = 24;
/// Below this size the tab row gives its row to the content.
const TAB_ROW_FROM: (u16, u16) = (40, 10);
/// With less room than this for the scope, the header drops the screen's name.
const SCOPE_ROOM: usize = 12;

/// Who else needs the user, or takes the keys, while the screen shows.
#[derive(Clone, Copy)]
struct Around<'a> {
    /// The decision that waits, which takes the footer's row.
    head: Option<&'a Head>,
    /// The screen owns the keys, so a focused field shows its cursor.
    keys: bool,
    /// It came back by itself and waits for a first move.
    held: bool,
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
    let paused = app.view.paused;
    let Some(screen) = app.review.as_mut() else {
        return false;
    };
    draw_header(frame, top, screen, paused, theme);
    // Either the notice or a reply's hint may be the newer one, so both show.
    let reasons = [app.notice.as_deref(), screen.hint.as_deref()];
    let rest = draw_hint(frame, middle, reasons, theme);
    draw_content(frame, rest, screen, theme, around.keys);
    draw_bottom(frame, bottom, screen, theme, around);
    true
}

fn around<'a>(app: &mut App, head: Option<&'a Head>) -> Around<'a> {
    Around {
        head,
        keys: app.input_owner(InputKind::Key) == InputOwner::Review,
        held: app.is_held(InputOwner::Review),
    }
}

fn draw_bottom(
    frame: &mut Frame,
    row: Rect,
    screen: &ReviewScreen,
    theme: &Theme,
    around: Around<'_>,
) {
    match around.head {
        Some(head) => paint_head_line(frame, row, head, theme),
        None => {
            let row = super::clear_of_mode_badge(row, frame.area());
            draw_footer(frame, row, screen, theme, around.held);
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

fn draw_header(frame: &mut Frame, area: Rect, screen: &ReviewScreen, paused: bool, theme: &Theme) {
    let right = screen.marked().map_or_else(String::new, |marked| {
        theme.chrome(&format!("marked {marked} "))
    });
    let width = usize::from(area.width);
    let room = width.saturating_sub(right.width() + 1);
    let left = theme.fit(&title(screen, paused, room, theme), room);
    let gap = width.saturating_sub(left.width() + right.width());
    let text = format!("{left}{}{right}", " ".repeat(gap));
    frame.render_widget(Paragraph::new(text).style(theme.title()), area);
}

/// The scope is cut to `room`, so that the state and the checks done stay.
fn title(screen: &ReviewScreen, paused: bool, room: usize, theme: &Theme) -> String {
    match &screen.held {
        Held::Review(review) if !screen.renewing => {
            let state = state_word(review.state, paused);
            let done = count(review.checks_done() as u64, "check");
            let after = theme.chrome(&format!(" · {state} · {done} done"));
            let room = room.saturating_sub(after.width());
            let mut name = theme.chrome(" Code review / ");
            if room < name.width() + SCOPE_ROOM {
                name = " ".into();
            }
            let scope = theme.clean(&review.scope.to_string());
            let scope = theme.fit(&scope, room.saturating_sub(name.width()));
            name + &scope + &after
        }
        _ => theme.chrome(" Code review / scope"),
    }
}

/// States are words: ASCII marks do not tell done from failed.
fn state_word(state: ReviewState, paused: bool) -> &'static str {
    match state {
        ReviewState::Running if paused => "paused",
        ReviewState::Running => "running",
        ReviewState::Stopped => "stopped",
        ReviewState::Interrupted => "interrupted",
        ReviewState::Complete => "complete",
    }
}

fn draw_content(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    theme: &Theme,
    keys: bool,
) {
    let size = (frame.area().width, frame.area().height);
    screen.hits.clear();
    let mut rows = Rows::new(area.width);
    match &screen.held {
        Held::Review(review) if !screen.renewing => {
            if size.0 >= TAB_ROW_FROM.0 && size.1 >= TAB_ROW_FROM.1 {
                rows.push(tab_row(screen.tab, theme));
            }
            tab_rows(&mut rows, screen.tab, review, theme);
        }
        _ => scope::rows(&mut rows, screen, theme),
    }
    rows.show(frame, area, screen, keys);
}

/// Why the last key, command or request did nothing stays above the footer.
fn draw_hint(frame: &mut Frame, area: Rect, reasons: [Option<&str>; 2], theme: &Theme) -> Rect {
    let reasons: Vec<&str> = reasons.into_iter().flatten().collect();
    if reasons.is_empty() || area.height <= 1 {
        return area;
    }
    let text = theme.clean(&reasons.join("\n"));
    let lines = wrap(&text, usize::from(area.width).max(1));
    let height = (lines.len() as u16).min(area.height - 1);
    let [rest, bottom] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(height)]).areas(area);
    let lines: Vec<Line> = lines.into_iter().map(Line::from).collect();
    frame.render_widget(Paragraph::new(lines).style(theme.warning()), bottom);
    rest
}

fn tab_row(shown: Tab, theme: &Theme) -> Row {
    let mut row = Row::default();
    for tab in Tab::ALL {
        row.push(" ", theme.text());
        let style = if tab == shown {
            theme.tab_active()
        } else {
            theme.dim()
        };
        row.button(format!(" {} ", tab.label()), style, Hit::Tab(tab));
    }
    row
}

fn tab_rows(rows: &mut Rows, tab: Tab, review: &ReviewInfo, theme: &Theme) {
    let state = match tab {
        Tab::Findings => findings_state(review),
        Tab::Coverage => coverage_state(review),
        Tab::Fix => format!("{} marked; no fix yet.", count(review.marked, "finding")),
    };
    rows.text(1, &theme.chrome(&state), theme.text());
    if let Some(reason) = &review.reason {
        rows.text(1, &theme.clean(reason), theme.warning());
    }
}

fn findings_state(review: &ReviewInfo) -> String {
    let open = count(review.findings(Some("open")), "open finding");
    let notes = count(review.findings(Some("note")), "note");
    let candidates = review.findings(Some("candidate"));
    format!("{open}, {notes}, {candidates} to confirm.")
}

fn coverage_state(review: &ReviewInfo) -> String {
    format!(
        "{} of {} done, {} skipped ({} unreadable), {} to run.",
        review.checks_done(),
        count(review.results.len() as u64, "check"),
        count(review.skipped, "file"),
        review.unreadable,
        count(review.missing, "part"),
    )
}

fn footer_keys(screen: &ReviewScreen) -> &'static [&'static str] {
    if screen.typing() {
        &[
            "Enter check, again starts",
            "Tab field",
            "←/→ cursor",
            "Esc back",
        ]
    } else if screen.on_scope_step() {
        &[
            "Enter check, again starts",
            "Tab field",
            "←/→ kind",
            ": actions",
            "? help",
            "Esc back",
        ]
    } else {
        &[
            "1-3 tabs",
            "n new review",
            ": actions",
            "? help",
            "Esc hide",
        ]
    }
}

fn draw_footer(frame: &mut Frame, area: Rect, screen: &ReviewScreen, theme: &Theme, held: bool) {
    let width = usize::from(area.width);
    let hint = if held {
        move_hint(theme, width, true)
    } else {
        theme.chrome(&fit_hint(footer_keys(screen), width, true))
    };
    frame.render_widget(Paragraph::new(hint).style(theme.bar()), area);
}
