//! The fields of the form: values side by side where they fit, else the chosen
//! one between arrows, and text fields.

use super::super::super::super::buffer::around_cursor;
use super::super::super::super::review::{Field, Hit, Kind, ScopeForm};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::rows::Row;
use super::super::text::marker;
use super::{severity_word, topic_word};
use crate::lean::code_review::Topic;
use unicode_width::UnicodeWidthStr;

/// Columns of the labels.
pub(super) const LABEL: usize = 11;
const TOPICS: [Topic; 3] = [Topic::Quality, Topic::Security, Topic::Both];

/// The cursor and the label of a field.
fn labelled(label: &str, field: Option<Field>, form: &ScopeForm, theme: &Theme) -> Row {
    let focused = form.focus == field;
    let mut row = Row::focused(focused);
    row.push(format!("{} ", marker(focused, theme)), theme.accent());
    let style = match focused {
        true => theme.title().add_modifier(Modifier::BOLD),
        false => theme.dim(),
    };
    row.button(format!("{label:<LABEL$}"), style, Hit::Field(field));
    row
}

/// Values side by side, the chosen one filled. False when they do not fit.
fn values(
    row: &mut Row,
    width: usize,
    focused: bool,
    values: &[(&str, bool, Hit)],
    theme: &Theme,
) -> bool {
    let needed: usize = values.iter().map(|(label, ..)| label.width() + 2).sum();
    if usize::from(row.width()) + needed > width {
        return false;
    }
    for (label, chosen, hit) in values {
        let style = match (chosen, focused) {
            (true, true) => theme.button(),
            (true, false) => theme.tab_active(),
            (false, _) => theme.dim(),
        };
        row.button(format!(" {label} "), style, *hit);
    }
    true
}

/// One value between arrows that turn it.
fn turned(row: &mut Row, value: &str, focused: bool, turn: impl Fn(bool) -> Hit, theme: &Theme) {
    let glyphs = theme.glyphs();
    let style = match focused {
        true => theme.button(),
        false => theme.tab_active(),
    };
    row.button(format!("{} ", glyphs.arrow_left), theme.dim(), turn(true));
    row.push(format!(" {value} "), style);
    row.button(format!(" {}", glyphs.arrow_right), theme.dim(), turn(false));
}

pub(super) fn kinds(width: usize, form: &ScopeForm, theme: &Theme) -> Row {
    let mut row = labelled("Kind", None, form, theme);
    let kinds = Kind::ALL.map(|kind| (kind.short(), kind == form.kind, Hit::Kind(kind)));
    let focused = form.focus.is_none();
    if !values(&mut row, width, focused, &kinds, theme) {
        let turn = |back| Hit::Turn { back };
        turned(&mut row, form.kind.label(), focused, turn, theme);
    }
    row
}

/// What is chosen for the review besides its scope.
pub(super) fn choice(width: usize, form: &ScopeForm, field: Field, theme: &Theme) -> Row {
    let mut row = labelled(field.label(), Some(field), form, theme);
    let focused = form.focus == Some(field);
    let choices = form.choices();
    let turn = |back| Hit::Choose { field, back };
    let (value, fits) = match field {
        Field::Topic => {
            let topics = TOPICS.map(|topic| {
                let chosen = topic == choices.topic;
                (topic_word(topic), chosen, Hit::Topic(topic))
            });
            let fits = values(&mut row, width, focused, &topics, theme);
            (topic_word(choices.topic).to_owned(), fits)
        }
        Field::Trifles => {
            let severities = [false, true].map(|trifles| {
                let chosen = trifles == choices.trifles;
                (severity_word(trifles), chosen, Hit::Trifles(trifles))
            });
            let fits = values(&mut row, width, focused, &severities, theme);
            (severity_word(choices.trifles).to_owned(), fits)
        }
        _ => (choices.reviewers.to_string(), false),
    };
    if !fits {
        turned(&mut row, &value, focused, turn, theme);
    }
    row
}

pub(super) fn text_field(width: usize, form: &ScopeForm, field: Field, theme: &Theme) -> Row {
    let mut row = labelled(field.label(), Some(field), form, theme);
    let (style, empty) = match form.focus == Some(field) {
        true => (theme.selected(), "type to search"),
        false => (theme.raised(), "nothing chosen yet"),
    };
    let input = form.text(field);
    if input.text.is_empty() {
        let start = row.width();
        row.cursor = (form.focus == Some(field)).then_some(start + 1);
        let room = width.saturating_sub(usize::from(start) + 1);
        let hint = theme.fit(empty, room);
        let pad = room.saturating_sub(hint.width());
        row.push(" ", style);
        let hint = format!("{hint}{}", " ".repeat(pad));
        row.button(hint, style.patch(theme.dim()), Hit::Field(Some(field)));
        return row;
    }
    row.push(" ", style);
    typed_text(&mut row, width, form, field, style);
    row
}

/// The text around its cursor, filled up to `width`.
pub(super) fn typed_text(
    row: &mut Row,
    width: usize,
    form: &ScopeForm,
    field: Field,
    style: Style,
) {
    let room = width.saturating_sub(usize::from(row.width()));
    let input = form.text(field);
    // The last column stays free for a cursor behind the text.
    let (shown, column) = around_cursor(&input.text, input.cursor, room.saturating_sub(1));
    let start = row.width();
    let focused = form.focus == Some(field);
    row.cursor = focused.then(|| start.saturating_add(column as u16));
    let pad = " ".repeat(room.saturating_sub(shown.width()));
    row.button(format!("{shown}{pad}"), style, Hit::Field(Some(field)));
}
