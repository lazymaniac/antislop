//! The list of groups and findings. Only the lines in view are made.

use super::super::super::review::{Findings, Hit, Line as ListLine, ReviewInfo};
use super::super::super::theme::{Theme, scrollbar};
use super::super::super::*;
use super::empty::empty_text;
use super::roomy;
use super::row::{line_spans, mark_columns};
use super::text::{marker, wrapped};
use unicode_width::UnicodeWidthStr;

/// What a tap reaches, the smaller targets first.
pub(super) type Hits = Vec<(Rect, Hit)>;

/// Returns what a tap on the drawn lines means.
pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) -> Hits {
    findings.height = usize::from(area.height);
    if findings.index.lines.is_empty() {
        let text = theme.chrome(&empty_text(findings, review));
        let lines = wrapped(&text, area.width);
        frame.render_widget(Paragraph::new(lines).style(theme.text()), area);
        return Hits::new();
    }
    let lines = &findings.index.lines;
    let spaced = roomy(frame.area());
    let group = |at: usize| matches!(lines[at], ListLine::Group(_));
    let gap = |at: usize| spaced && opens_part(at, group);
    findings.top = in_view(
        findings.top,
        findings.at,
        (findings.height, lines.len()),
        gap,
    );
    let rows = with_gaps((findings.top, lines.len()), findings.height, gap);
    let shown = visible(findings, area.width, &rows, theme);
    frame.render_widget(Paragraph::new(shown), area);
    draw_scrollbar(frame, area, (lines.len(), findings.top), theme);
    line_hits(area, &rows, |at| {
        mark_columns(findings, lines[at], area.width)
    })
}

/// A tap on a row means its line. `mark` gives the first column and the width
/// of a line's checkbox.
pub(super) fn line_hits(
    area: Rect,
    rows: &[Option<usize>],
    mark: impl Fn(usize) -> Option<(u16, u16)>,
) -> Hits {
    let mut hits = Hits::new();
    for (y, at) in (area.y..).zip(rows) {
        let Some(at) = *at else {
            continue;
        };
        let line = Rect::new(area.x, y, area.width, 1);
        if let Some((start, width)) = mark(at) {
            let mark = Rect::new(area.x + start, y, width, 1);
            hits.push((mark.intersection(line), Hit::Mark(at)));
        }
        hits.push((line, Hit::Line(at)));
    }
    hits
}

/// Whether a free row belongs above line `at`: above a group, but not between
/// folded ones.
pub(super) fn opens_part(at: usize, group: impl Fn(usize) -> bool) -> bool {
    group(at) && at > 0 && !group(at - 1)
}

/// Beside a list that does not fit, in the margin right of it.
pub(super) fn draw_scrollbar(
    frame: &mut Frame,
    area: Rect,
    (lines, top): (usize, usize),
    theme: &Theme,
) {
    let margin = Rect::new(area.right(), area.y, 1, area.height);
    if margin.right() <= frame.area().right() && roomy(frame.area()) {
        let height = usize::from(area.height);
        scrollbar(frame.buffer_mut(), theme, margin, lines, top, height);
    }
}

/// The first line to draw, so that line `at` of `lines` is among `height` rows.
/// Where `gap` holds, a line has a free row above it, unless it is the first
/// one drawn.
pub(super) fn in_view(
    top: usize,
    at: usize,
    (height, lines): (usize, usize),
    gap: impl Fn(usize) -> bool,
) -> usize {
    let first_before = |last: usize| {
        let mut first = last;
        let mut used = 1;
        while first > 0 {
            used += 1 + usize::from(gap(first));
            if used > height {
                break;
            }
            first -= 1;
        }
        first
    };
    let below = first_before(at);
    let last = lines.checked_sub(1).map_or(0, first_before);
    top.min(at).max(below).min(last)
}

/// The line of each row from line `top` on, as many as `height` has room for;
/// `None` is a free row.
pub(super) fn with_gaps(
    (top, lines): (usize, usize),
    height: usize,
    gap: impl Fn(usize) -> bool,
) -> Vec<Option<usize>> {
    let mut rows = Vec::new();
    for at in top..lines {
        if rows.len() >= height {
            break;
        }
        if at > top && gap(at) {
            rows.push(None);
        }
        rows.push(Some(at));
    }
    rows.truncate(height);
    rows
}

/// Draws the line of each row.
pub(super) fn drawn(
    rows: &[Option<usize>],
    draw: impl Fn(usize) -> Line<'static>,
) -> Vec<Line<'static>> {
    let rows = rows.iter();
    rows.map(|at| at.map_or_else(Line::default, &draw))
        .collect()
}

fn visible(
    findings: &Findings,
    width: u16,
    rows: &[Option<usize>],
    theme: &Theme,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let lines = &findings.index.lines;
    drawn(rows, |at| {
        let current = at == findings.at;
        let mut spans = line_spans(findings, lines[at], width, theme);
        let marker = marker(current && !findings.reading(), theme);
        spans.insert(0, Span::styled(marker, theme.accent()));
        let used: usize = spans.iter().map(|span| span.content.width()).sum();
        spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
        let group = matches!(lines[at], ListLine::Group(_));
        Line::from(spans).style(line_style(current, group, theme))
    })
}

/// A group stands out by its background.
pub(super) fn line_style(current: bool, group: bool, theme: &Theme) -> Style {
    match (current, group) {
        (true, _) => theme.selected(),
        (false, true) => theme.card(),
        (false, false) => theme.text(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::review::{Finding, Page};
    use serde_json::json;

    fn listed(count: u32) -> Findings {
        let row = |number: u32| -> Finding {
            serde_json::from_value(json!({
                "id": format!("id{number}"), "number": number, "check": "R053",
                "origin": "judged", "severity": "high", "state": "open",
                "path": "a.rs", "line": number, "marked": false,
                "outcome": null, "revision": 1
            }))
            .unwrap()
        };
        let mut findings = Findings::default();
        let rows = (1..=count).map(row).collect();
        findings.merge(Page {
            findings: rows,
            more: false,
        });
        findings.height = 20;
        findings
    }

    #[test]
    fn the_drawn_rows_follow_the_viewport_and_not_the_findings() {
        let theme = Theme::new(true, false);
        let shown = |count: u32| {
            let findings = listed(count);
            let lines = (findings.top, findings.index.lines.len());
            let rows = with_gaps(lines, findings.height, |_| false);
            visible(&findings, 80, &rows, &theme).len()
        };
        for count in [30, 2500, 25_000] {
            assert_eq!(shown(count), 20, "{count}");
        }
        assert_eq!(shown(3), 4);
    }

    /// Five groups of two findings, whose first lines are 0, 3, 6, 9 and 12.
    #[test]
    fn the_cursor_and_the_last_line_stay_in_view_between_free_rows() {
        let gap = |at: usize| at.is_multiple_of(3);
        for height in 1..20 {
            for at in 0..15 {
                for before in 0..15 {
                    let top = in_view(before, at, (height, 15), gap);
                    let drawn = with_gaps((top, 15), height, gap);
                    assert!(
                        drawn.contains(&Some(at)),
                        "{at} from {before} in {height}: {drawn:?}"
                    );
                    assert!(drawn.len() <= height);
                }
            }
        }
        assert_eq!(in_view(9, 14, (30, 15), gap), 0, "all of it fits");
        assert_eq!(in_view(14, 14, (5, 15), gap), 11);
    }
}
