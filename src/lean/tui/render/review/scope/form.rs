//! The form as a card: a row for each field, and below it what the focused one
//! means. That row is free otherwise, so nothing moves.

use super::super::super::super::review::{CHOICES, ReviewScreen, ScopeCheck};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::rows::Rows;
use super::choose::{self, LABEL};
use super::{choice_note, heading, kind_note, menu, next_step, unread_rows};

/// Columns before what belongs to a label.
const INDENT: usize = 3 + LABEL;

pub(super) fn rows(area: Rect, screen: &ReviewScreen, theme: &Theme) -> Rows {
    let mut rows = Rows::for_card(area.width);
    let width = rows.width;
    heading(&mut rows, "What to review", theme);
    unread_rows(&mut rows, 0, screen, theme);
    let form = &screen.form;
    rows.push(choose::kinds(width, form, theme));
    rows.text(INDENT, kind_note(form.kind), theme.dim());
    rows.gap();
    for &field in form.kind.fields() {
        rows.push(choose::text_field(width, form, field, theme));
        menu::rows(&mut rows, INDENT - 1, area.height, (form, field), theme);
        rows.gap();
    }
    for field in CHOICES {
        rows.push(choose::choice(width, form, field, theme));
        match form.focus == Some(field) {
            true => rows.text(INDENT, choice_note(form.choices(), field), theme.dim()),
            false => rows.gap(),
        }
    }
    let shown_with_result = matches!(
        screen.check,
        ScopeCheck::Checked(_) | ScopeCheck::Starting(_)
    );
    match shown_with_result {
        true => rows.drop_last(),
        false => next_step(&mut rows, 2, screen, theme),
    }
    rows
}
