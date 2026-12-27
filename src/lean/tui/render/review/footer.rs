//! The keys that work where the screen is.

use super::super::super::app::jump_guard::move_hint;
use super::super::super::review::{Grouping, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::fit_hint;
use super::super::super::*;

pub(super) fn draw_footer(
    frame: &mut Frame,
    area: Rect,
    screen: &ReviewScreen,
    theme: &Theme,
    held: bool,
) {
    let width = usize::from(area.width);
    let hint = if held {
        move_hint(theme, width, true)
    } else {
        theme.chrome(&fit_hint(&keys(screen), width, true))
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

fn keys(screen: &ReviewScreen) -> Vec<&'static str> {
    if screen.on_findings() {
        return findings_keys(screen);
    }
    let keys = if screen.typing() {
        TYPING
    } else if screen.on_scope_step() {
        SCOPE
    } else {
        TABS
    };
    keys.to_vec()
}

fn findings_keys(screen: &ReviewScreen) -> Vec<&'static str> {
    let findings = &screen.findings;
    if findings.menu.is_some() {
        return MENU.to_vec();
    }
    if findings.searching {
        return SEARCH.to_vec();
    }
    if findings.reading() {
        return DETAIL.to_vec();
    }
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
