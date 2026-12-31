//! The coverage tab: the totals above the list, then the list, one row in full
//! or the state menu.

mod detail;
mod row;
mod words;
mod written;

use super::super::super::review::{Coverage, CoverageLine, Findings, Grouping, Held, ReviewInfo};
use super::super::super::review::{ReviewScreen, STATES, Skipped};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::findings::{areas, draw_notice, draw_search, notice};
use super::list::{Hits, draw_scrollbar, drawn, in_view, line_hits, opens_part, with_gaps};
use super::text::{cut, wrapped};
use super::{menu, roomy};
use crate::lean::code_review::CheckStatus;
use std::iter;

pub(super) fn draw_coverage(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    theme: &Theme,
    keys: bool,
) {
    let ReviewScreen {
        held,
        findings,
        coverage,
        hits,
        ..
    } = screen;
    let Held::Review(review) = held else {
        return;
    };
    let notice = notice(frame.area(), failure(coverage, findings), review);
    let sized = areas(frame.area(), area, coverage.searching, notice.is_some());
    let [status, under, body] = sized;
    if coverage.searching {
        draw_search(frame, status, &coverage.filter.text, theme, keys);
    } else {
        draw_totals(frame, status, coverage, review, theme);
    }
    draw_notice(frame, under, notice.as_deref().unwrap_or_default(), theme);
    hits.extend(draw_body(frame, body, coverage, (review, findings), theme));
}

/// Why a part of the list is missing.
fn failure(coverage: &Coverage, findings: &Findings) -> Option<String> {
    if let Skipped::Failed(reason) = &coverage.skipped {
        return Some(format!("✗ skipped files: {reason}"));
    }
    if coverage.grouping != Grouping::File {
        return None;
    }
    let files = coverage.files.failed.as_ref();
    let files = files.map(|reason| format!("✗ files: {reason}"));
    // Which failures name no place is in the findings.
    let found = findings.listing.failed.as_ref();
    let found = found.map(|reason| format!("✗ findings: {reason}"));
    let reading = (!coverage.files.answered()).then(|| "reading the files".to_owned());
    files.or(found).or(reading)
}

/// "11 failed   20 passed …", after the filter when one is set.
fn draw_totals(
    frame: &mut Frame,
    row: Rect,
    coverage: &Coverage,
    review: &ReviewInfo,
    theme: &Theme,
) {
    let count = |status: CheckStatus| {
        let found = review.results.iter();
        let found = found.filter(|check| check.status == status).count();
        let (.., style) = words::state_look(status, theme);
        let style = if found == 0 { theme.dim() } else { style };
        Span::styled(format!("{found} {}   ", words::state_name(status)), style)
    };
    let filter = match filter_text(coverage) {
        filter if filter.is_empty() => " ".to_owned(),
        filter => format!(" filter: {}   ", theme.clean(&filter)),
    };
    let spans = iter::once(Span::styled(filter, theme.dim()));
    let spans = spans.chain(STATES.map(count)).collect();
    let (spans, _) = cut(spans, usize::from(row.width), theme);
    frame.render_widget(Paragraph::new(Line::from(spans)), row);
}

fn filter_text(coverage: &Coverage) -> String {
    let states = coverage.filter.states.iter();
    let mut parts: Vec<String> = states
        .map(|&state| words::state_name(state).into())
        .collect();
    if !coverage.filter.text.is_empty() {
        parts.push(format!("/{}", coverage.filter.text.text));
    }
    parts.join(", ")
}

/// The menu, one row in full or the list.
fn draw_body(
    frame: &mut Frame,
    body: Rect,
    coverage: &mut Coverage,
    held: (&ReviewInfo, &Findings),
    theme: &Theme,
) -> Hits {
    if let Some(cursor) = coverage.menu {
        draw_menu(frame, body, coverage, cursor, theme);
    } else if coverage.open.is_some() {
        detail::draw(frame, body, coverage, held, theme);
    } else {
        return draw_list(frame, body, coverage, held, theme);
    }
    Hits::new()
}

fn draw_menu(frame: &mut Frame, area: Rect, coverage: &Coverage, cursor: usize, theme: &Theme) {
    let choices = STATES.map(|state| menu::Entry {
        heading: "State (none = all)",
        checked: coverage.filter.states.contains(&state),
        label: words::state_name(state).into(),
    });
    menu::draw_entries(frame, area, &choices, cursor, theme);
}

fn draw_list(
    frame: &mut Frame,
    area: Rect,
    coverage: &mut Coverage,
    held: (&ReviewInfo, &Findings),
    theme: &Theme,
) -> Hits {
    coverage.height = usize::from(area.height);
    let lines = &coverage.index.lines;
    if lines.is_empty() {
        let text = theme.chrome("No check matches the filter.");
        let lines = wrapped(&text, area.width);
        frame.render_widget(Paragraph::new(lines).style(theme.text()), area);
        return Hits::new();
    }
    let spaced = roomy(frame.area());
    let group = |at: usize| matches!(lines[at], CoverageLine::Group(_));
    let gap = |at: usize| spaced && opens_part(at, group);
    let size = (coverage.height, lines.len());
    coverage.top = in_view(coverage.top, coverage.at, size, gap);
    let rows = row::Rows::new(coverage, held, usize::from(area.width), theme);
    let shown = with_gaps((coverage.top, lines.len()), coverage.height, gap);
    let text = drawn(&shown, |at| rows.line(lines[at], at == coverage.at));
    frame.render_widget(Paragraph::new(text), area);
    draw_scrollbar(frame, area, (lines.len(), coverage.top), theme);
    line_hits(area, &shown, |_| None)
}
