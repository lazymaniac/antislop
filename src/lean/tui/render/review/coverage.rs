//! The coverage tab: the totals above the list, then the list, one row in full
//! or the state menu.

mod detail;
mod row;
mod written;

use super::super::super::review::{Coverage, Findings, Grouping, Held, ReviewInfo};
use super::super::super::review::{ReviewScreen, STATES, Skipped};
use super::super::super::theme::Theme;
use super::super::super::view::wrap;
use super::super::super::*;
use super::findings::{areas, draw_notice, draw_search, notice};
use super::list::in_view;
use super::menu;
use crate::lean::code_review::CheckStatus;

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
    draw_body(frame, body, coverage, (review, findings), theme);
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
        format!("{found} {}", row::state_name(status))
    };
    let totals = STATES.map(count).join("   ");
    let text = match filter_text(coverage) {
        filter if filter.is_empty() => format!(" {totals}"),
        filter => format!(" filter: {}   {totals}", theme.clean(&filter)),
    };
    let text = theme.fit(&text, usize::from(row.width));
    frame.render_widget(Paragraph::new(text).style(theme.dim()), row);
}

fn filter_text(coverage: &Coverage) -> String {
    let states = coverage.filter.states.iter();
    let mut parts: Vec<String> = states.map(|&state| row::state_name(state).into()).collect();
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
) {
    if let Some(cursor) = coverage.menu {
        draw_menu(frame, body, coverage, cursor, theme);
    } else if coverage.open.is_some() {
        detail::draw(frame, body, coverage, held, theme);
    } else {
        draw_list(frame, body, coverage, held, theme);
    }
}

fn draw_menu(frame: &mut Frame, area: Rect, coverage: &Coverage, cursor: usize, theme: &Theme) {
    let choices = STATES.map(|state| menu::Entry {
        heading: "State (none = all)",
        checked: coverage.filter.states.contains(&state),
        label: row::state_name(state).into(),
    });
    menu::draw_entries(frame, area, &choices, cursor, theme);
}

fn draw_list(
    frame: &mut Frame,
    area: Rect,
    coverage: &mut Coverage,
    held: (&ReviewInfo, &Findings),
    theme: &Theme,
) {
    coverage.height = usize::from(area.height);
    let lines = &coverage.index.lines;
    if lines.is_empty() {
        let text = theme.chrome("No check matches the filter.");
        let wrapped = wrap(&text, usize::from(area.width).max(1));
        let wrapped: Vec<Line> = wrapped.into_iter().map(Line::from).collect();
        frame.render_widget(Paragraph::new(wrapped).style(theme.text()), area);
        return;
    }
    coverage.top = in_view(coverage.top, coverage.at, coverage.height, lines.len());
    let rows = row::Rows::new(coverage, held, usize::from(area.width), theme);
    let shown = lines.iter().enumerate().skip(coverage.top);
    let shown = shown.take(coverage.height);
    let drawn: Vec<Line> = shown
        .map(|(at, &line)| rows.line(line, at == coverage.at))
        .collect();
    frame.render_widget(Paragraph::new(drawn), area);
}
