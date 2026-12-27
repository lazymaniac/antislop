//! The findings tab: the line above the list, then the list, the detail or the
//! filter menu.

use super::super::super::InputBuffer;
use super::super::super::buffer::around_cursor;
use super::super::super::review::{Findings, Grouping, Held, ReviewInfo, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::{TAB_ROW_FROM, detail, list, menu};
use unicode_width::UnicodeWidthStr;

/// From this width the list and the detail are side by side.
const BESIDE_FROM: u16 = 90;

pub(super) fn draw_findings(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    theme: &Theme,
    keys: bool,
) {
    let ReviewScreen { held, findings, .. } = screen;
    let Held::Review(review) = held else {
        return;
    };
    findings.wide = frame.area().width >= BESIDE_FROM;
    // An empty list says why it could not be read itself.
    let stale = findings.listing.failed.as_ref();
    let stale = stale.filter(|_| !findings.index.lines.is_empty());
    let stale = stale.map(|reason| format!("✗ {reason}"));
    let notice = notice(frame.area(), stale, review);
    let sized = areas(frame.area(), area, findings.searching, notice.is_some());
    let [status, under, body] = sized;
    if findings.searching {
        draw_search(frame, status, &findings.filter.text, theme, keys);
    } else {
        draw_line(frame, status, findings, review, theme);
    }
    draw_notice(frame, under, notice.as_deref().unwrap_or_default(), theme);
    draw_body(frame, body, findings, review, theme);
}

/// The menu, the detail, both panes or the list.
fn draw_body(
    frame: &mut Frame,
    body: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) {
    if findings.menu.is_some() {
        menu::draw(frame, body, findings, theme);
    } else if findings.covers_list() {
        detail::draw(frame, body, findings, theme);
    } else if findings.wide && !findings.index.lines.is_empty() {
        beside(frame, body, findings, review, theme);
    } else {
        list::draw(frame, body, findings, review, theme);
    }
}

fn beside(
    frame: &mut Frame,
    area: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) {
    let [left, line, right] = Layout::horizontal([
        Constraint::Percentage(55),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(area);
    list::draw(frame, left, findings, review, theme);
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_set(theme.borders())
        .border_style(theme.separator(false));
    frame.render_widget(block, line);
    detail::draw(frame, right, findings, theme);
}

fn tall(size: Rect) -> bool {
    size.width >= TAB_ROW_FROM.0 && size.height >= TAB_ROW_FROM.1
}

/// Why the list is stale or incomplete, or why the review stopped. A small
/// terminal has no room for the second.
pub(super) fn notice(size: Rect, failure: Option<String>, review: &ReviewInfo) -> Option<String> {
    failure.or_else(|| review.reason.clone().filter(|_| tall(size)))
}

/// The line above the list, the notice and the room below them. A small
/// terminal keeps the line only while the text filter is typed.
pub(super) fn areas(size: Rect, area: Rect, searching: bool, notice: bool) -> [Rect; 3] {
    let line = u16::from(tall(size) || searching);
    Layout::vertical([
        Constraint::Length(line),
        Constraint::Length(u16::from(notice)),
        Constraint::Min(0),
    ])
    .areas(area)
}

pub(super) fn draw_notice(frame: &mut Frame, row: Rect, notice: &str, theme: &Theme) {
    let text = theme.chrome(&theme.clean(notice)).replace('\n', " ");
    let text = theme.fit(&text, usize::from(row.width));
    frame.render_widget(Paragraph::new(text).style(theme.warning()), row);
}

fn draw_line(
    frame: &mut Frame,
    row: Rect,
    findings: &Findings,
    review: &ReviewInfo,
    theme: &Theme,
) {
    let width = usize::from(row.width);
    let mut left = match findings.grouping {
        Grouping::Check => " by check".to_owned(),
        Grouping::File => " by file".to_owned(),
    };
    let filter = findings.filter.describe();
    if !filter.is_empty() {
        left = format!("{left}   filter: {}", theme.clean(&filter));
    }
    let left = theme.fit(&left, width);
    let waiting = review.findings(Some("candidate"));
    let right = (waiting > 0).then(|| format!("{waiting} wait for a 2nd agent "));
    let room = width.saturating_sub(left.width() + 1);
    let right = right
        .filter(|right| right.width() <= room)
        .unwrap_or_default();
    let gap = width.saturating_sub(left.width() + right.width());
    let text = format!("{left}{}{right}", " ".repeat(gap));
    frame.render_widget(Paragraph::new(text).style(theme.dim()), row);
}

pub(super) fn draw_search(
    frame: &mut Frame,
    row: Rect,
    buffer: &InputBuffer,
    theme: &Theme,
    keys: bool,
) {
    let room = usize::from(row.width).saturating_sub(3);
    let (shown, column) = around_cursor(&buffer.text, buffer.cursor, room);
    let text = format!(" /{}", theme.clean(shown));
    frame.render_widget(Paragraph::new(text).style(theme.selected()), row);
    if keys && row.width > 0 {
        let column = u16::try_from(column + 2).unwrap_or(u16::MAX);
        let x = row.x + column.min(row.width - 1);
        frame.set_cursor_position((x, row.y));
    }
}
