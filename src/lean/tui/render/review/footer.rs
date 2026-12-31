//! The keys that work where the screen is.

use super::super::super::app::jump_guard::move_hint;
use super::super::super::graph::Scenery;
use super::super::super::review::{Finding, Findings, FixButton, Grouping, Held, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::fit_hint;
use super::super::super::*;
use super::Around;
use crate::lean::store::ReviewState;
use unicode_width::UnicodeWidthStr;

/// A key and where a tap presses it.
pub(super) type Pressed = (Rect, KeyCode, KeyModifiers);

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
    let line = keys_apart(&hint, theme);
    frame.render_widget(Paragraph::new(line).style(theme.bar()), area);
    let mut pressed = Vec::new();
    let dot = theme.chrome(DOT).width() as u16;
    let mut x = area.x;
    for part in hint.split(DOT) {
        let shown = theme.chrome(part);
        let place = Rect::new(x, area.y, shown.width() as u16, 1);
        // Lets the office look show the key as one of a keyboard.
        scenery.name_key(place, &shown);
        if !around.held {
            pressed.extend(pressed_by(part, place.intersection(area), theme));
        }
        x = place.right() + dot;
    }
    pressed
}

/// The keys that `hint` in `area` names. Of two, as in `←/→ finding`, the last
/// one takes the words behind them too.
fn pressed_by(hint: &str, area: Rect, theme: &Theme) -> Vec<Pressed> {
    let named = hint.split(' ').next().unwrap_or_default();
    let names: Vec<&str> = match named.len() {
        1 => vec![named],
        _ => named.split('/').collect(),
    };
    let mut pressed = Vec::new();
    let mut x = area.x;
    for (at, name) in names.iter().enumerate() {
        let next = match at + 1 == names.len() {
            true => area.right(),
            false => x + theme.chrome(name).width() as u16 + 1,
        };
        let place = Rect::new(x, area.y, next.saturating_sub(x), 1);
        let key = key_named(name);
        pressed.extend(key.map(|(code, modifiers)| (place.intersection(area), code, modifiers)));
        x = next;
    }
    pressed
}

/// The key that a hint calls `name`; `None` for a range such as `1-3`.
fn key_named(name: &str) -> Option<(KeyCode, KeyModifiers)> {
    let letter = |name: &str| {
        let mut letters = name.chars();
        letters.next().filter(|_| letters.next().is_none())
    };
    if let Some(name) = name.strip_prefix("ctrl+") {
        let code = KeyCode::Char(letter(name)?);
        return Some((code, KeyModifiers::CONTROL));
    }
    let code = match name.to_ascii_lowercase().as_str() {
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "space" => KeyCode::Char(' '),
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        _ => KeyCode::Char(letter(name)?),
    };
    Some((code, KeyModifiers::NONE))
}

/// The keys stand out from what they do.
fn keys_apart(hint: &str, theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    for (at, part) in hint.split(DOT).enumerate() {
        if at > 0 {
            spans.push(Span::styled(theme.chrome(DOT), theme.dim()));
        }
        let key = part.find(' ').unwrap_or(part.len());
        let (key, meaning) = part.split_at(key);
        spans.push(Span::styled(theme.chrome(key), theme.accent()));
        spans.push(Span::styled(theme.chrome(meaning), theme.dim()));
    }
    Line::from(spans)
}

/// Between two keys.
const DOT: &str = " · ";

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
    if rows.iter().any(|row| screen.findings.marks.shown(row)) && screen.fix_agents().is_some() {
        keys.push("t agents");
    }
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
