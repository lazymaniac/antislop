//! What stands below the rows: the text that is being asked for, why the last
//! key did nothing, or what the row with the cursor is for.

use super::super::super::buffer::around_cursor;
use super::super::super::settings::{Hit, Prompt, SettingsScreen};
use super::super::super::view::wrap;
use super::super::super::*;
use super::super::rows::{Row, Rows};

/// Rows of an explanation; the rest of it is cut off.
const ABOUT: usize = 5;

pub(super) fn rows(screen: &SettingsScreen, width: u16, theme: &Theme) -> Rows<Hit> {
    let mut rows = Rows::new(width);
    rows.push(line(width, theme));
    if let Some(prompt) = &screen.prompt {
        prompt_rows(&mut rows, prompt, theme);
    }
    if let Some(problem) = &screen.problem {
        rows.text(1, &theme.clean(problem), theme.warning());
    } else if screen.prompt.is_none() {
        let about = about(screen);
        for line in cut(&theme.clean(&about), rows.width.saturating_sub(2), theme) {
            rows.text(1, &line, theme.text());
        }
    }
    rows
}

fn line(width: u16, theme: &Theme) -> Row<Hit> {
    let mut row = Row::default();
    row.push(theme.chrome("─").repeat(usize::from(width)), theme.dim());
    row
}

/// What the row is for, or else the page.
fn about(screen: &SettingsScreen) -> String {
    let row = screen.current().map(|item| item.about);
    let row = row.filter(|about| !about.is_empty());
    row.unwrap_or_else(|| screen.tab().about().into())
}

/// The first lines of a text, with a mark where more follows.
fn cut(text: &str, width: usize, theme: &Theme) -> Vec<String> {
    let mut lines = wrap(text, width.max(1));
    if lines.len() > ABOUT {
        lines.truncate(ABOUT);
        let last = format!("{}{}", lines[ABOUT - 1].trim_end(), theme.glyphs().ellipsis);
        lines[ABOUT - 1] = theme.fit(&last, width);
    }
    lines
}

fn prompt_rows(rows: &mut Rows<Hit>, prompt: &Prompt, theme: &Theme) {
    rows.text(1, &theme.clean(&prompt.question.title()), theme.title());
    let input = &prompt.input;
    // The mark before the text and a column for the cursor after it.
    let room = rows.width.saturating_sub(4);
    let (shown, column) = around_cursor(&input.text, input.cursor, room);
    let mut row = Row::focused(true);
    row.push(theme.chrome(" › "), theme.accent());
    row.cursor = Some(row.width() + column as u16);
    row.push(theme.clean(shown), theme.text());
    rows.push(row);
    rows.text(1, prompt.question.hint(), theme.dim());
}
