//! The scope step: the form, what the check found and the next step.

use super::super::super::buffer::around_cursor;
use super::super::super::review::{
    CHOICES, Failure, Field, Held, Hit, Kind, ReviewScreen, ScopeCheck,
};
use super::super::super::theme::Theme;
use super::preview::preview_rows;
use super::row::NARROW;
use super::rows::{Row, Rows};
use super::text::cursor_style;
use crate::lean::code_review::{Choices, Topic};
use unicode_width::UnicodeWidthStr;

/// Columns of the labels, where there is room for them.
const LABEL: usize = 10;
const KINDS: &str = "whole project, path, symbol, commit, range or uncommitted changes";

pub(super) fn rows(rows: &mut Rows, screen: &ReviewScreen, theme: &Theme) {
    if let Held::Unavailable(reason) | Held::StartedUnread(reason) = &screen.held {
        rows.text(1, &theme.clean(reason), theme.err());
    }
    rows.push(kind_row(rows.width, screen, theme));
    for field in screen.form.kind.fields() {
        rows.push(field_row(rows.width, screen, *field, theme));
    }
    for field in CHOICES {
        rows.push(choice_row(rows.width, screen, field, theme));
    }
    match &screen.check {
        ScopeCheck::Unchecked => button(rows, "[ Check scope ]", theme),
        ScopeCheck::Checking(_) => rows.text(1, &theme.chrome("Checking the scope…"), theme.dim()),
        ScopeCheck::Checked(preview) => {
            preview_rows(rows, preview, theme);
            button(rows, "[ Start review ]", theme);
        }
        ScopeCheck::Starting(preview) => {
            preview_rows(rows, preview, theme);
            rows.text(1, &theme.chrome("Starting the review…"), theme.dim());
        }
        ScopeCheck::Refused(failure) => refusal_rows(rows, failure, theme),
    }
}

fn refusal_rows(rows: &mut Rows, failure: &Failure, theme: &Theme) {
    rows.text(1, &theme.clean(&failure.reason), theme.err());
    let outcome = if failure.uncertain {
        "The reply was lost; the review may have started."
    } else {
        "No agent was started."
    };
    rows.text(1, outcome, theme.warning());
    button(rows, "[ Check scope ]", theme);
}

fn button(rows: &mut Rows, label: &str, theme: &Theme) {
    let mut row = Row::default();
    row.push(" ", theme.text());
    row.button(label, theme.button(), Hit::Start);
    rows.push(row);
}

fn marker(focused: bool) -> &'static str {
    if focused { "> " } else { "  " }
}

fn kind_row(width: usize, screen: &ReviewScreen, theme: &Theme) -> Row {
    let focused = screen.form.focus.is_none();
    let mut row = Row::focused(focused);
    row.push(marker(focused), theme.accent());
    if width >= NARROW {
        row.button(
            format!("{:<LABEL$}", "Kind"),
            theme.text(),
            Hit::Field(None),
        );
    }
    let room = width.saturating_sub(usize::from(row.width()) + 4);
    let label = theme.fit(screen.form.kind.label(), room);
    row.button("< ", theme.dim(), Hit::Turn { back: true });
    row.button(label, cursor_style(focused, theme), Hit::Field(None));
    row.button(" >", theme.dim(), Hit::Turn { back: false });
    describe_kinds(&mut row, width, screen.form.kind, theme);
    row
}

fn describe_kinds(row: &mut Row, width: usize, kind: Kind, theme: &Theme) {
    let room = width.saturating_sub(usize::from(row.width()) + 4);
    if kind != Kind::Uncommitted && room >= 12 {
        row.push("    ", theme.text());
        row.push(theme.fit(KINDS, room), theme.faint());
    }
}

/// What is chosen for the review besides its scope, between arrows.
fn choice_row(width: usize, screen: &ReviewScreen, field: Field, theme: &Theme) -> Row {
    let focused = screen.form.focus == Some(field);
    let mut row = Row::focused(focused);
    row.push(marker(focused), theme.accent());
    if width >= NARROW {
        let label = format!("{:<LABEL$}", field.label());
        row.button(label, theme.text(), Hit::Field(Some(field)));
    }
    let (value, note) = chosen(screen.form.choices(), field);
    let turn = |back| Hit::Choose { field, back };
    row.button("< ", theme.dim(), turn(true));
    row.button(value, cursor_style(focused, theme), Hit::Field(Some(field)));
    row.button(" >", theme.dim(), turn(false));
    let room = width.saturating_sub(usize::from(row.width()) + 4);
    if note.width() <= room {
        row.push(format!("    {note}"), theme.faint());
    }
    row
}

/// The value of a choice and what it means.
fn chosen(choices: Choices, field: Field) -> (String, &'static str) {
    if field == Field::Topic {
        let (value, note) = match choices.topic {
            Topic::Quality => ("quality", "correct, clear, tested and safe code"),
            Topic::Security => (
                "security",
                "weaknesses in the code, and dependencies that are behind or unsafe",
            ),
            Topic::Both => ("quality and security", "both in one review"),
        };
        return (value.to_owned(), note);
    }
    if field == Field::Reviewers {
        return (
            choices.reviewers.to_string(),
            "agents at a time; each keeps its place and takes files until none are left",
        );
    }
    (
        severities(choices).to_owned(),
        "which findings are reported",
    )
}

/// Which findings a review reports.
pub(super) fn severities(choices: Choices) -> &'static str {
    if choices.trifles {
        "all, also low"
    } else {
        "medium and above"
    }
}

fn field_row(width: usize, screen: &ReviewScreen, field: Field, theme: &Theme) -> Row {
    let focused = screen.form.focus == Some(field);
    let mut row = Row::focused(focused);
    row.push(marker(focused), theme.accent());
    // On a narrow terminal the labels give their room to the values.
    let pad = if width >= NARROW {
        LABEL
    } else {
        field.label().len() + 1
    };
    let label = format!("{:<pad$}", field.label());
    row.button(label, theme.text(), Hit::Field(Some(field)));
    let room = width.saturating_sub(usize::from(row.width()));
    let input = screen.form.text(field);
    // The last column stays free for a cursor behind the text.
    let (shown, column) = around_cursor(&input.text, input.cursor, room.saturating_sub(1));
    let start = row.width();
    row.cursor = focused.then(|| start.saturating_add(column as u16));
    let pad = " ".repeat(room.saturating_sub(shown.width()));
    let style = cursor_style(focused, theme);
    row.button(format!("{shown}{pad}"), style, Hit::Field(Some(field)));
    row
}
