//! The keys that work where the screen is.

use super::super::super::app::jump_guard::move_hint;
use super::super::super::review::{Finding, Findings, FixButton, Grouping, Held, ReviewScreen};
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
const FIX_DETAIL: &[&str] = &["↑/↓ scroll", "? help", "esc back"];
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
    if screen.on_fix() {
        return fix_keys(screen, paused);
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

fn fix_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    if screen.fix.detail.open {
        let shown = screen.finding_at_cursor();
        let space = shown.and_then(|finding| space_key(screen, finding));
        return space
            .into_iter()
            .chain(FIX_DETAIL.iter().copied())
            .collect();
    }
    let mut keys = recheck_keys(screen, paused);
    keys.extend(cursor_keys(screen));
    let rows = &screen.findings.listing.rows;
    if rows.iter().any(|row| screen.findings.marks.shown(row)) && screen.rigor().is_some() {
        keys.push("t rigor");
    }
    if rows.iter().any(|row| row.fix.is_some()) {
        keys.push("p fix session");
    }
    let failed = screen.findings.listing.failed.is_some();
    if failed || matches!(screen.fix_button(), FixButton::Failed(_)) {
        keys.push("r ask again");
    }
    keys.extend(TABS);
    keys
}

/// What Enter and Space do where the cursor is.
fn cursor_keys(screen: &ReviewScreen) -> Vec<&'static str> {
    let Some(finding) = screen.finding_at_cursor() else {
        let offered = matches!(screen.fix_button(), FixButton::Offer(_));
        return offered.then_some("enter create plan").into_iter().collect();
    };
    let space = space_key(screen, finding);
    ["enter detail"].into_iter().chain(space).collect()
}

/// What Space does to the finding; nothing to one in progress.
fn space_key(screen: &ReviewScreen, finding: &Finding) -> Option<&'static str> {
    let marked = screen.findings.marks.shown(finding);
    let space = if marked { "space unmark" } else { "space mark" };
    finding.markable().then_some(space)
}

/// The review's own keys, with Ctrl+R named for a recheck that failed or was
/// stopped.
fn recheck_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    let mut keys = run_keys(screen, paused);
    let Held::Review(review) = &screen.held else {
        return keys;
    };
    let rows = screen.findings.listing.rows.iter();
    let unchecked = rows.filter(|row| row.unchecked && !screen.findings.marks.shown(row));
    let unchecked = unchecked.count() as u64;
    if unchecked == 0 || review.runs(paused) {
        return keys;
    }
    keys.retain(|key| *key != "ctrl+r continue");
    let key = if review.missing > unchecked {
        "ctrl+r check again, continues the review"
    } else {
        "ctrl+r check again"
    };
    keys.insert(0, key);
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
