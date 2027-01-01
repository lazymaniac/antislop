//! The keys that work where the screen is.

use super::super::super::app::jump_guard::move_hint;
use super::super::super::graph::Scenery;
use super::super::super::review::{Finding, Findings, FixButton, Grouping, Held, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::fit_hint;
use super::super::super::*;
use super::super::key_row::{Pressed, draw_keys};
use super::Around;
use crate::lean::store::ReviewState;

/// Returns the keys that a tap on their hint presses.
pub(super) fn draw_footer(
    frame: &mut Frame,
    area: Rect,
    (screen, scenery): (&ReviewScreen, &mut Scenery),
    theme: &Theme,
    around: Around<'_>,
) -> Vec<Pressed> {
    let width = usize::from(area.width);
    let hint = if around.held {
        move_hint(theme, width, true)
    } else {
        fit_hint(&keys(screen, around.paused), width, true)
    };
    draw_keys(frame, area, (&hint, around.held), scenery, theme)
}

const TYPING: &[&str] = &[
    "Enter check, again starts",
    "↑/↓ field",
    "←/→ cursor",
    "Esc back",
];
const CHOOSING: &[&str] = &[
    "Enter take",
    "↑/↓ choose",
    "Tab next field",
    "Esc close the list",
];
const SCOPE: &[&str] = &[
    "Enter check, again starts",
    "↑/↓ field",
    "←/→ choose",
    ": actions",
    "? help",
    "Esc back",
];
/// A row or a finding shown in full.
const READING: &[&str] = &["↑/↓ scroll", "? help", "esc back"];
const TABS: &[&str] = &[
    "↑/↓ move",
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
        findings_keys(screen, paused)
    } else if screen.on_coverage() {
        coverage_keys(screen, paused)
    } else if screen.on_fix() {
        fix_keys(screen, paused)
    } else if screen.form.choosing() {
        CHOOSING.to_vec()
    } else if screen.typing() {
        TYPING.to_vec()
    } else {
        SCOPE.to_vec()
    }
}

/// What `g` does to a list grouped like this.
fn group_key(grouping: Grouping) -> &'static str {
    match grouping {
        Grouping::Check => "g by file",
        Grouping::File => "g by check",
    }
}

/// Continue is offered only when the review says that something is missing.
fn run_keys(screen: &ReviewScreen, paused: bool) -> Vec<&'static str> {
    let Held::Review(review) = &screen.held else {
        return Vec::new();
    };
    let running = review.state == ReviewState::Running;
    let stop = running.then_some("ctrl+x stop");
    let resume = review.can_continue(paused).then_some("ctrl+r continue");
    let choices = review.choices.filter(|_| review.may_go_on());
    let choices = choices.map(|_| ["+/- reviewers", "s severity"]);
    let keys = stop.into_iter().chain(resume);
    keys.chain(choices.into_iter().flatten()).collect()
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
    let list = [
        "↑/↓ move",
        group_key(coverage.grouping),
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
        return space.into_iter().chain(READING.iter().copied()).collect();
    }
    let mut keys = recheck_keys(screen, paused);
    keys.extend(cursor_keys(screen));
    let rows = &screen.findings.listing.rows;
    let marked = rows.iter().any(|row| screen.findings.marks.shown(row));
    if marked && screen.fix_agents().is_some() && screen.fix_rounds().is_none() {
        keys.push("t agents");
    }
    keys.extend(rounds_keys(screen));
    if rows.iter().any(|row| row.fix.is_some()) {
        keys.push("p show the fix");
    }
    let failed = screen.findings.listing.failed.is_some();
    if failed || matches!(screen.fix_button(), FixButton::Failed(_)) {
        keys.push("r ask again");
    }
    keys.extend(TABS);
    keys
}

/// Who approves the plans of rounds, and the end of rounds that run.
fn rounds_keys(screen: &ReviewScreen) -> Vec<&'static str> {
    let running = screen.fix_rounds().is_some();
    if !running && !matches!(screen.fix_button(), FixButton::Queue(_)) {
        return Vec::new();
    }
    let plans = match screen.accepts_plans() {
        true => "a plans: reviewer approves",
        false => "a plans: you approve",
    };
    let end = running.then_some("x end the rounds");
    [plans].into_iter().chain(end).collect()
}

/// What Enter and Space do where the cursor is.
fn cursor_keys(screen: &ReviewScreen) -> Vec<&'static str> {
    let Some(finding) = screen.finding_at_cursor() else {
        let enter = match screen.fix_button() {
            FixButton::Offer(_) => Some("enter create plan"),
            FixButton::Queue(_) => Some("enter start the rounds"),
            _ => screen.bulk_at_cursor().map(|_| "enter mark these"),
        };
        return enter.into_iter().collect();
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
    let retry = findings.listing.failed.is_some().then_some("r read again");
    let list = [
        "↑/↓ move",
        "space mark",
        "a all shown",
        group_key(findings.grouping),
        "f filter",
        "/ text",
        "enter detail",
        "? help",
        "esc hide",
    ];
    retry.into_iter().chain(list).collect()
}
