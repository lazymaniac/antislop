//! The findings tab: the line above the list, then the list, the detail or the
//! filter menu.

use super::super::super::InputBuffer;
use super::super::super::buffer::around_cursor;
use super::super::super::review::{Findings, Grouping, Held, ReviewInfo, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::list::Hits;
use super::rows::grouped;
use super::text::{one_line, severity_style};
use super::{detail, list, menu, roomy, tall};
use crate::lean::code_review::Severity;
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
    let ReviewScreen {
        held,
        findings,
        hits,
        ..
    } = screen;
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
    hits.extend(draw_body(frame, body, findings, review, theme));
}

/// The menu, the detail, both panes or the list.
fn draw_body(
    frame: &mut Frame,
    body: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) -> Hits {
    if findings.menu.is_some() {
        menu::draw(frame, body, findings, theme);
        Hits::new()
    } else if findings.covers_list() {
        let mark = detail::draw(frame, body, findings, theme);
        mark.into_iter().collect()
    } else if findings.wide && !findings.index.lines.is_empty() {
        beside(frame, body, findings, review, theme)
    } else {
        list::draw(frame, body, findings, review, theme)
    }
}

fn beside(
    frame: &mut Frame,
    area: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) -> Hits {
    let [left, _, right] = Layout::horizontal([
        Constraint::Percentage(55),
        Constraint::Length(2),
        Constraint::Min(0),
    ])
    .areas(area);
    let mut hits = list::draw(frame, left, findings, review, theme);
    hits.extend(detail::draw(frame, right, findings, theme));
    hits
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
    let [status, under, _, body] = Layout::vertical([
        Constraint::Length(line),
        Constraint::Length(u16::from(notice)),
        Constraint::Length(u16::from(roomy(size))),
        Constraint::Min(0),
    ])
    .areas(area);
    [status, under, body]
}

pub(super) fn draw_notice(frame: &mut Frame, row: Rect, notice: &str, theme: &Theme) {
    let text = theme.chrome(&one_line(notice, theme));
    let text = theme.fit(&text, usize::from(row.width));
    frame.render_widget(Paragraph::new(text).style(theme.warning()), row);
}

/// From this width the line holds the grouping and the counts.
const BOTH_FROM: u16 = 56;

fn draw_line(
    frame: &mut Frame,
    row: Rect,
    findings: &Findings,
    review: &ReviewInfo,
    theme: &Theme,
) {
    let mut left = match findings.grouping {
        // The counts say more where only one of both fits.
        _ if row.width < BOTH_FROM => String::new(),
        Grouping::Check => " by check".to_owned(),
        Grouping::File => " by file".to_owned(),
    };
    let filter = findings.filter.describe();
    if !filter.is_empty() {
        left = format!("{left}   filter: {}", theme.clean(&filter));
    }
    let waiting = review.findings(Some("candidate"));
    let waiting = (waiting > 0).then(|| {
        let text = format!("{waiting} wait for a 2nd agent ");
        vec![Span::styled(text, theme.warn())]
    });
    let left = Span::styled(left, theme.dim());
    let right = [waiting.unwrap_or_default(), severities(findings, theme)];
    draw_split(frame, row, left, right, theme);
}

/// How many of the shown findings have each severity.
fn severities(findings: &Findings, theme: &Theme) -> Vec<Span<'static>> {
    let count = |severity: Severity| {
        let rows = findings
            .index
            .groups
            .iter()
            .flat_map(|group| &group.members);
        rows.filter(|&&row| findings.listing.rows[row].severity == severity)
            .count()
    };
    let counts = Severity::ALL.map(|severity| (severity, count(severity)));
    let counts = counts.into_iter().filter(|(_, count)| *count > 0);
    counts
        .map(|(severity, count)| {
            let text = format!("  {} {}", grouped(count as u64), severity.name());
            Span::styled(text, severity_style(severity, theme))
        })
        .collect()
}

/// `left`, cut to the row, and at its end the parts of `right` that fit.
pub(super) fn draw_split(
    frame: &mut Frame,
    row: Rect,
    mut left: Span<'static>,
    right: [Vec<Span<'static>>; 2],
    theme: &Theme,
) {
    let width = usize::from(row.width);
    left.content = theme.fit(&left.content, width).into();
    let mut room = width.saturating_sub(left.content.width() + 1);
    let mut shown = Vec::new();
    for part in right {
        let needed: usize = part.iter().map(|span| span.content.width()).sum();
        if needed <= room {
            room -= needed;
            shown.extend(part);
        }
    }
    let gap = if shown.is_empty() { 0 } else { room + 1 };
    let mut spans = vec![left, Span::raw(" ".repeat(gap))];
    spans.extend(shown);
    frame.render_widget(Paragraph::new(Line::from(spans)), row);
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
