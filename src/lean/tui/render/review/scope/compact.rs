//! The form where every row and column counts: no cards, no free rows, and the
//! result between the form and the button.

use super::super::super::super::review::{
    CHOICES, Field, Hit, ReviewScreen, ScopeCheck, ScopeForm,
};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::preview::preview_rows;
use super::super::row::NARROW;
use super::super::rows::{Row, Rows};
use super::super::text::{cursor_style, marker};
use super::choose::typed_text;
use super::{menu, next_step, severity_word, topic_word, unread_rows};

/// Columns of the labels, where there is room for them.
const LABEL: usize = 10;

pub(super) fn rows(area: Rect, screen: &ReviewScreen, theme: &Theme) -> Rows {
    let mut rows = Rows::new(area.width);
    let width = rows.width;
    let form = &screen.form;
    unread_rows(&mut rows, 1, screen, theme);
    let turn = |back| Hit::Turn { back };
    let kind = form.kind.label();
    rows.push(turned_row(width, form, None, ("Kind", kind), turn, theme));
    for &field in form.kind.fields() {
        rows.push(field_row(width, form, field, theme));
        menu::rows(&mut rows, 2, area.height, (form, field), theme);
    }
    for field in CHOICES {
        let value = value(form, field);
        let turn = |back| Hit::Choose { field, back };
        let label = (field.label(), value.as_str());
        rows.push(turned_row(width, form, Some(field), label, turn, theme));
    }
    if let ScopeCheck::Checked(preview) | ScopeCheck::Starting(preview) = &screen.check {
        preview_rows(&mut rows, preview, 1, theme);
    }
    next_step(&mut rows, 1, screen, theme);
    rows
}

fn value(form: &ScopeForm, field: Field) -> String {
    let choices = form.choices();
    match field {
        Field::Topic => topic_word(choices.topic).to_owned(),
        Field::Trifles => severity_word(choices.trifles).to_owned(),
        _ => choices.reviewers.to_string(),
    }
}

fn started(focused: bool, theme: &Theme) -> Row {
    let mut row = Row::focused(focused);
    row.push(format!("{} ", marker(focused, theme)), theme.accent());
    row
}

/// A value between arrows; a narrow terminal has no room for its label.
fn turned_row(
    width: usize,
    form: &ScopeForm,
    field: Option<Field>,
    (label, value): (&str, &str),
    turn: impl Fn(bool) -> Hit,
    theme: &Theme,
) -> Row {
    let focused = form.focus == field;
    let mut row = started(focused, theme);
    if width >= NARROW {
        row.button(format!("{label:<LABEL$}"), theme.text(), Hit::Field(field));
    }
    let glyphs = theme.glyphs();
    let room = width.saturating_sub(usize::from(row.width()) + 4);
    let value = theme.fit(value, room);
    row.button(format!("{} ", glyphs.arrow_left), theme.dim(), turn(true));
    row.button(value, cursor_style(focused, theme), Hit::Field(field));
    row.button(format!(" {}", glyphs.arrow_right), theme.dim(), turn(false));
    row
}

fn field_row(width: usize, form: &ScopeForm, field: Field, theme: &Theme) -> Row {
    let focused = form.focus == Some(field);
    let mut row = started(focused, theme);
    // On a narrow terminal the labels give their room to the values.
    let pad = if width >= NARROW {
        LABEL
    } else {
        field.label().len() + 1
    };
    let label = format!("{:<pad$}", field.label());
    row.button(label, theme.text(), Hit::Field(Some(field)));
    typed_text(&mut row, width, form, field, cursor_style(focused, theme));
    row
}
