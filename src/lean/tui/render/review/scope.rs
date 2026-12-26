//! The scope step: the form, what the check found and the next step.

use super::super::super::buffer::around_cursor;
use super::super::super::review::{Failure, Field, Held, Hit, Kind, ReviewScreen, ScopeCheck};
use super::super::super::theme::Theme;
use super::preview::preview_rows;
use super::rows::{Row, Rows};
use unicode_width::UnicodeWidthStr;

/// Below this width the labels give their room to the values.
const NARROW: usize = 32;
const KINDS: &str = "whole project, path, symbol, commit, range or uncommitted changes";

pub(super) fn rows(rows: &mut Rows, screen: &ReviewScreen, theme: &Theme) {
    if let Held::Unavailable(reason) | Held::StartedUnread(reason) = &screen.held {
        rows.text(1, &theme.clean(reason), theme.err());
    }
    rows.push(kind_row(rows.width, screen, theme));
    for field in screen.form.kind.fields() {
        rows.push(field_row(rows.width, screen, *field, theme));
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
        row.button("Kind    ", theme.text(), Hit::Field(None));
    }
    let room = width.saturating_sub(usize::from(row.width()) + 4);
    let label = theme.fit(screen.form.kind.label(), room);
    let style = if focused {
        theme.selected()
    } else {
        theme.text()
    };
    row.button("< ", theme.dim(), Hit::Turn { back: true });
    row.button(label, style, Hit::Field(None));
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

fn field_row(width: usize, screen: &ReviewScreen, field: Field, theme: &Theme) -> Row {
    let focused = screen.form.focus == Some(field);
    let mut row = Row::focused(focused);
    row.push(marker(focused), theme.accent());
    let pad = if width >= NARROW {
        8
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
    let style = if focused {
        theme.selected()
    } else {
        theme.text()
    };
    let pad = " ".repeat(room.saturating_sub(shown.width()));
    row.button(format!("{shown}{pad}"), style, Hit::Field(Some(field)));
    row
}
