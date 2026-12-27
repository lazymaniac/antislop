//! The keys that work where the screen is.

use super::super::super::app::jump_guard::move_hint;
use super::super::super::review::{Findings, Grouping, Held, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::fit_hint;
use super::super::super::*;
use super::Around;
use crate::lean::store::ReviewState;

pub(super) fn draw_footer(
    frame: &mut Frame,
    area: Rect,
    screen: &ReviewScreen,
    theme: &Theme,
    around: Around<'_>,
) {
    let width = usize::from(area.width);
    let hint = if around.held {
        move_hint(theme, width, true)
    } else {
        theme.chrome(&fit_hint(&keys(screen, around.paused), width, true))
    };
    frame.render_widget(Paragraph::new(hint).style(theme.bar()), area);
}

const TYPING: &[&str] = &[
    "Enter check, again starts",
    "Tab field",
    "←/→ cursor",
    "Esc back",
];
const SCOPE: &[&str] = &[
    "Enter check, again starts",
    "Tab field",
    "←/→ kind",
    ": actions",
    "? help",
    "Esc back",
];
const READING: &[&str] = &["↑/↓ scroll", "? help", "esc back"];
const TABS: &[&str] = &[
    "1-3 tabs",
    "n new review",
    ": actions",
    "? help",
    "Esc hide",
];
const MENU: &[&str] = &["space toggle", "r reset", "esc close"];
const SEARCH: &[&str] = &["Enter keep", "Esc clear"];
const DETAIL: &[&str] = &[
    "space mark",
    "←/→ finding",
    "↑/↓ scroll",
    "? help",
    "esc back",
];

fn keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    if screen.on_findings() {
        return findings_keys(screen, paused);
    }
    if screen.on_coverage() {
        return coverage_keys(screen, paused);
    }
    if screen.on_scope_step() {
        let keys = if screen.typing() { TYPING } else { SCOPE };
        return keys.to_vec();
    }
    let mut keys = run_keys(screen, paused);
    keys.extend(TABS);
    keys
}

/// Continue is offered only when the review says that something is missing.
fn run_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    let Held::Review(review) = &screen.held else {
        return Vec::new();
    };
    let running = review.state == ReviewState::Running;
    let stop = running.then_some("ctrl+x stop");
    let resume = review.can_continue(paused).then_some("ctrl+r continue");
    stop.into_iter().chain(resume).collect()
}

fn coverage_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    let coverage = &screen.coverage;
    if coverage.menu.is_some() {
        return MENU.to_vec();
    }
    if coverage.searching {
        return SEARCH.to_vec();
    }
    if coverage.open.is_some() {
        return READING.to_vec();
    }
    let group = match coverage.grouping {
        Grouping::Check => "g by file",
        Grouping::File => "g by check",
    };
    let list = [
        group,
        "z fold",
        "f filter",
        "/ text",
        "enter open",
        "i reason",
        "? help",
        "esc hide",
    ];
    let mut keys = run_keys(screen, paused);
    keys.extend(list);
    keys
}

fn findings_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    let findings = &screen.findings;
    if findings.menu.is_some() {
        return MENU.to_vec();
    }
    if findings.searching {
        return SEARCH.to_vec();
    }
    let mut keys = run_keys(screen, paused);
    match findings.reading() {
        true => keys.extend(DETAIL),
        false => keys.extend(list_keys(findings)),
    }
    keys
}

fn list_keys(findings: &Findings) -> Vec<&'static str> {
    let group = match findings.grouping {
        Grouping::Check => "g by file",
        Grouping::File => "g by check",
    };
    let retry = findings.listing.failed.is_some().then_some("r read again");
    let list = [
        "space mark",
        "a all shown",
        group,
        "f filter",
        "/ text",
        "enter detail",
        "? help",
        "esc hide",
    ];
    retry.into_iter().chain(list).collect()
}
