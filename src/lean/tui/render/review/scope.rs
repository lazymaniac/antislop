//! The scope step: the form, what the check found and the next step. Where
//! there is room, the form and the result are cards, side by side on a wide
//! terminal.

mod choose;
mod compact;
mod form;
mod menu;

use super::super::super::review::{Failure, Field, Held, Hit, Kind, ReviewScreen, ScopeCheck};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::preview::preview_rows;
use super::roomy;
use super::rows::{Row, Rows, Scroll};
use super::text::button_label;
use crate::lean::code_review::{Choices, Topic};

/// From this size the form and the result are side by side.
const BESIDE_FROM: (u16, u16) = (132, 28);
/// Columns of the form beside the result.
const FORM: u16 = 82;
const NOT_CHECKED: &str = "Enter lists the files and the checks. No agent starts before you have seen \
     them and press Enter again.";

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    theme: &Theme,
    keys: bool,
) {
    let size = frame.area();
    if !roomy(size) {
        let rows = compact::rows(area, screen, theme);
        return show(frame, area, screen, rows, keys);
    }
    if size.width < BESIDE_FROM.0 || size.height < BESIDE_FROM.1 {
        let mut rows = Rows::new(area.width);
        rows.card(form::rows(area, screen, theme), theme.card());
        if let Some(result) = result(area.width, screen, theme) {
            rows.gap();
            rows.card(result, theme.card());
        }
        return show(frame, area, screen, rows, keys);
    }
    let [left, right] =
        Layout::horizontal([Constraint::Length(FORM), Constraint::Min(0)]).areas(area);
    let mut rows = Rows::new(left.width);
    rows.card(form::rows(left, screen, theme), theme.card());
    let own = Scroll {
        top: &mut 0,
        follow: true,
    };
    rows.show(frame, left, &mut screen.hits, own, keys);
    let result = result(right.width, screen, theme).unwrap_or_else(|| waiting(right.width, theme));
    let mut rows = Rows::new(right.width);
    rows.card(result, theme.card());
    show(frame, right, screen, rows, keys);
}

/// The rows that the scroll keys move.
fn show(frame: &mut Frame, area: Rect, screen: &mut ReviewScreen, rows: Rows, keys: bool) {
    let scroll = Scroll {
        top: &mut screen.scroll,
        follow: screen.follow_focus,
    };
    rows.show(frame, area, &mut screen.hits, scroll, keys);
}

fn heading(rows: &mut Rows, title: &str, theme: &Theme) {
    rows.text(0, title, theme.accent().add_modifier(Modifier::BOLD));
    rows.gap();
}

/// The card that shows what the check found; `None` before there is anything.
fn result(width: u16, screen: &ReviewScreen, theme: &Theme) -> Option<Rows> {
    let mut rows = Rows::for_card(width);
    match &screen.check {
        ScopeCheck::Unchecked | ScopeCheck::Checking(_) | ScopeCheck::Refused(_) => return None,
        ScopeCheck::Checked(preview) | ScopeCheck::Starting(preview) => {
            heading(&mut rows, "What it covers", theme);
            preview_rows(&mut rows, preview, 0, theme);
            rows.gap();
        }
    }
    next_step(&mut rows, 0, screen, theme);
    Some(rows)
}

/// What stands beside the form until the scope is checked.
fn waiting(width: u16, theme: &Theme) -> Rows {
    let mut rows = Rows::for_card(width);
    heading(&mut rows, "What it covers", theme);
    rows.text(0, NOT_CHECKED, theme.dim());
    rows
}

/// What the check came to, and the button of the next step.
fn next_step(rows: &mut Rows, indent: usize, screen: &ReviewScreen, theme: &Theme) {
    match &screen.check {
        ScopeCheck::Unchecked => button(rows, indent, "Check scope", theme),
        ScopeCheck::Checked(_) => button(rows, indent, "Start review", theme),
        ScopeCheck::Checking(_) => {
            rows.text(indent, &theme.chrome("Checking the scope…"), theme.dim());
        }
        ScopeCheck::Starting(_) => {
            rows.text(indent, &theme.chrome("Starting the review…"), theme.dim());
        }
        ScopeCheck::Refused(failure) => refusal_rows(rows, indent, failure, theme),
    }
}

fn refusal_rows(rows: &mut Rows, indent: usize, failure: &Failure, theme: &Theme) {
    rows.text(indent, &theme.clean(&failure.reason), theme.err());
    let outcome = if failure.uncertain {
        "The reply was lost; the review may have started."
    } else {
        "No agent was started."
    };
    rows.text(indent, outcome, theme.warning());
    button(rows, indent, "Check scope", theme);
}

fn button(rows: &mut Rows, indent: usize, label: &str, theme: &Theme) {
    let mut row = Row::default();
    row.push(" ".repeat(indent), theme.text());
    row.button(button_label(label, theme), theme.button(), Hit::Start);
    rows.push(row);
}

/// Why the session's review cannot be read.
fn unread_rows(rows: &mut Rows, indent: usize, screen: &ReviewScreen, theme: &Theme) {
    if let Held::Unavailable(reason) | Held::StartedUnread(reason) = &screen.held {
        rows.text(indent, &theme.clean(reason), theme.err());
    }
}

fn kind_note(kind: Kind) -> &'static str {
    match kind {
        Kind::Project => "Every file of the project.",
        Kind::Path => "One file, or everything in a directory.",
        Kind::Symbol => "The file that declares a function, a type or another name.",
        Kind::Commit => "What one commit changed.",
        Kind::Range => "What changed from one commit to another.",
        Kind::Uncommitted => "What you changed and did not commit yet.",
    }
}

/// What the value of a choice means.
fn choice_note(choices: Choices, field: Field) -> &'static str {
    match (field, choices.topic) {
        (Field::Topic, Topic::Quality) => "Correct, clear, tested and safe code.",
        (Field::Topic, Topic::Security) => {
            "Weaknesses in the code, and dependencies that are behind or unsafe."
        }
        (Field::Topic, Topic::Both) => "Both in one review.",
        (Field::Reviewers, _) => "Agents at a time. Each takes files until none are left.",
        _ => "Which findings are reported.",
    }
}

fn topic_word(topic: Topic) -> &'static str {
    match topic {
        Topic::Quality => "Quality",
        Topic::Security => "Security",
        Topic::Both => "Quality and security",
    }
}

fn severity_word(trifles: bool) -> &'static str {
    match trifles {
        true => "All, also low",
        false => "Medium and above",
    }
}

/// Which findings a review reports.
pub(super) fn severities(choices: Choices) -> &'static str {
    match choices.trifles {
        true => "all, also low",
        false => "medium and above",
    }
}
