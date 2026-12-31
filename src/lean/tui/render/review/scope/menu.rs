//! The menu below the focused text field: the entries that match what is typed,
//! or why there are none.

use super::super::super::super::review::{Field, Hit, Listed, ScopeForm};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::rows::{Row, Rows, grouped};
use super::super::text::{fit_end, marker, one_line};
use crate::lean::code_review::{Offered, Suggestion};
use unicode_width::UnicodeWidthStr;

/// Entries shown at once where there is room.
const MOST: usize = 8;
/// Narrower than this, the notes give their room to the entries.
const NOTES_FROM: usize = 40;

/// Adds the menu of `field` while it is open.
pub(super) fn rows(
    rows: &mut Rows,
    indent: usize,
    height: u16,
    (form, field): (&ScopeForm, Field),
    theme: &Theme,
) {
    let suggest = &form.suggest;
    let focused = form.focus == Some(field) && suggest.open;
    let Some(offered) = form.offered().filter(|_| focused) else {
        return;
    };
    if !form.choosing() {
        let (text, style) = nothing(suggest.listed(offered), offered, theme);
        rows.text(indent + 1, &text, style);
        return;
    }
    let most = MOST.min(usize::from(height / 3)).max(1);
    let shown = most.min(suggest.len());
    // The cursor stays in the middle until an end of the list is reached.
    let top = suggest.cursor.saturating_sub(shown / 2);
    let top = top.min(suggest.len() - shown);
    let listed = top..top + shown;
    let entries: Vec<(usize, &Suggestion)> = listed
        .filter_map(|row| Some((row, suggest.entry(offered, row)?)))
        .collect();
    let room = rows.width.saturating_sub(indent);
    let widths = widths(&entries, room);
    for (row, entry) in entries {
        let current = row == suggest.cursor;
        rows.push(entry_row(indent, (row, entry), current, widths, theme));
    }
    if height >= 12 {
        rows.text(indent + 2, &position(form, offered), theme.dim());
    }
}

/// What stands in for the entries while there are none.
fn nothing(listed: &Listed, offered: Offered, theme: &Theme) -> (String, Style) {
    let what = match offered {
        Offered::Paths => "files",
        Offered::Symbols => "names in the source files",
        Offered::Commits => "commits",
        Offered::Revisions => "branches, tags and commits",
    };
    match listed {
        Listed::Unread | Listed::Reading => {
            (theme.chrome(&format!("Reading the {what}…")), theme.dim())
        }
        Listed::Failed(reason) => {
            let reason = one_line(reason, theme);
            (format!("Nothing to choose from: {reason}"), theme.warn())
        }
        Listed::Ready(_) => (
            "Nothing matches. Enter checks what you typed.".into(),
            theme.dim(),
        ),
    }
}

/// "3 of 1,695"; a list that was cut says so.
fn position(form: &ScopeForm, offered: Offered) -> String {
    let suggest = &form.suggest;
    let at = grouped(suggest.cursor as u64 + 1);
    let of = grouped(suggest.len() as u64);
    let cut = matches!(suggest.listed(offered), Listed::Ready(found) if found.more);
    let cut = if cut {
        "; there are more, which you can type"
    } else {
        ""
    };
    format!("{at} of {of}{cut}")
}

/// The columns of the entries and of their notes.
fn widths(entries: &[(usize, &Suggestion)], room: usize) -> (usize, usize) {
    let room = room.saturating_sub(3);
    if room < NOTES_FROM || entries.iter().all(|(_, entry)| entry.note.is_empty()) {
        return (room, 0);
    }
    let longest = entries.iter().map(|(_, entry)| entry.value.width()).max();
    let value = longest.unwrap_or_default().min(room * 3 / 5);
    (value, room - value - 2)
}

fn entry_row(
    indent: usize,
    (at, entry): (usize, &Suggestion),
    current: bool,
    (value_width, note_width): (usize, usize),
    theme: &Theme,
) -> Row {
    let style = match current {
        true => theme.selected(),
        false => theme.raised(),
    };
    let value = fit_end(&one_line(&entry.value, theme), value_width, theme);
    let pad = " ".repeat(value_width.saturating_sub(value.width()));
    let mut row = Row::focused(true);
    row.push(" ".repeat(indent), Style::default());
    let hit = Hit::Offered(at);
    let cursor = format!("{} ", marker(current, theme));
    row.button(cursor, style.patch(theme.accent()), hit);
    row.button(format!("{value}{pad} "), style, hit);
    if note_width > 0 {
        let note = theme.fit(&one_line(&entry.note, theme), note_width);
        let pad = " ".repeat(note_width.saturating_sub(note.width()));
        row.button(format!(" {note}{pad} "), style.patch(theme.dim()), hit);
    }
    row
}
