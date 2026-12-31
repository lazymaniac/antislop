//! The rows of a page under their headings. On a narrow screen the value of a
//! row stands below its name.

use super::super::super::settings::{Hit, Item, Page, SettingsScreen};
use super::super::super::*;
use super::super::review::{cursor_style, mark_style, marker, padded};
use super::super::rows::{Row, Rows};
use unicode_width::UnicodeWidthStr;

/// Narrower than this, a value gets a row of its own.
const BESIDE_FROM: usize = 60;
/// Columns before the name of a row: the cursor, and the checkbox.
const BOX: usize = 6;

pub(super) fn rows(screen: &SettingsScreen, width: u16, spaced: bool, theme: &Theme) -> Rows<Hit> {
    let mut rows = Rows::new(width);
    if let Some(welcome) = screen.welcome() {
        rows.text(1, welcome, theme.ok());
        rows.gap();
    }
    if !screen.search().is_empty() || screen.page().is_searchable() && screen.is_searching() {
        rows.push(search(screen, theme));
    }
    let items = screen.items();
    if items.is_empty() {
        rows.text(1, nothing(screen), theme.dim());
    }
    let columns = Columns::of(&items, rows.width);
    let mut heading = "";
    for (at, item) in items.iter().enumerate() {
        if item.heading != heading {
            heading = &item.heading;
            if spaced && at > 0 {
                rows.gap();
            }
            rows.text(1, heading, theme.accent().add_modifier(Modifier::BOLD));
        }
        columns.push(&mut rows, (at, screen), item, theme);
    }
    rows
}

fn nothing(screen: &SettingsScreen) -> &'static str {
    match screen.page() {
        _ if !screen.is_loaded() => "The settings are being read.",
        _ if !screen.search().is_empty() => "Nothing here fits the search.",
        Page::Fallbacks(_) => "There is no other profile yet. n under Profiles makes one.",
        _ => "This is not there any more.",
    }
}

fn search(screen: &SettingsScreen, theme: &Theme) -> Row<Hit> {
    let mut row = Row::default();
    row.push(" / ", theme.accent());
    let start = row.width();
    let input = screen.search();
    row.push(theme.clean(&input.text), theme.text());
    let column = input.text[..input.cursor].width() as u16;
    row.cursor = screen.is_searching().then_some(start + column);
    row
}

/// How wide the parts of a row are, the same for all rows of a page.
struct Columns {
    width: usize,
    /// The names of the rows that have a value beside them.
    label: usize,
    beside: bool,
    boxes: bool,
}

impl Columns {
    fn of(items: &[Item], width: usize) -> Self {
        let boxes = items.iter().any(|item| item.switch.is_some());
        let room = width.saturating_sub(if boxes { BOX } else { 2 } + 1);
        let valued = items.iter().filter(|item| !item.value.is_empty());
        let longest = valued.map(|item| item.label.width() + 2).max();
        Self {
            width: room,
            label: longest.unwrap_or(0).min(room * 3 / 5),
            beside: width >= BESIDE_FROM,
            boxes,
        }
    }

    fn push(
        &self,
        rows: &mut Rows<Hit>,
        (at, screen): (usize, &SettingsScreen),
        item: &Item,
        theme: &Theme,
    ) {
        let current = at == screen.cursor();
        let quiet = match current {
            true => cursor_style(true, theme),
            false => theme.dim(),
        };
        let note = theme.chrome(screen.note_of(item));
        let noted = if note.is_empty() { 0 } else { note.width() + 2 };
        let name = self.name(item, noted);
        let mut row = Row::focused(current);
        let label = name.unwrap_or(self.width);
        self.push_name(&mut row, (at, item), label, (current, theme));
        if name.is_none() {
            rows.push(std::mem::replace(&mut row, Row::focused(current)));
            row.push(" ".repeat(if self.boxes { BOX } else { 2 } + 2), quiet);
        }
        let room = self.width.saturating_sub(name.unwrap_or(2) + noted);
        let value = theme.chrome(&theme.clean(&item.value));
        row.button(padded(&value, room, theme), quiet, Hit::Row(at));
        let note = format!("{note:>noted$}");
        row.button(note, quiet.patch(theme.accent()), Hit::Row(at));
        rows.push(row);
    }

    /// The room of the name when the rest, with a note of `noted` columns, fits
    /// beside it; `None` when the rest needs a row of its own.
    fn name(&self, item: &Item, noted: usize) -> Option<usize> {
        if !item.value.is_empty() {
            return self.beside.then_some(self.label);
        }
        let room = self.width.saturating_sub(noted);
        (noted == 0 || item.label.width() <= room).then_some(room)
    }

    /// The cursor, the checkbox if the page has any, and the name.
    fn push_name(
        &self,
        row: &mut Row<Hit>,
        (at, item): (usize, &Item),
        room: usize,
        (current, theme): (bool, &Theme),
    ) {
        let style = cursor_style(current, theme);
        row.button(marker(current, theme) + " ", style, Hit::Row(at));
        let (mark, look) = match &item.switch {
            Some(switch) if switch.on => ("[x] ", mark_style(true, theme)),
            Some(_) => ("[ ] ", mark_style(false, theme)),
            None => ("    ", style),
        };
        if self.boxes {
            row.button(mark, style.patch(look), Hit::Switch(at));
        }
        let label = padded(&theme.clean(&item.label), room, theme);
        row.button(label, style, Hit::Row(at));
    }
}
