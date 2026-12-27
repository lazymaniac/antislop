//! The filter menu in place of the list, scrolled to its cursor.

use super::super::super::review::{Choice, Findings};
use super::super::super::theme::Theme;
use super::super::super::*;

/// A checkbox of a menu; entries with one heading stand together.
pub(super) struct Entry {
    pub heading: &'static str,
    pub checked: bool,
    pub label: String,
}

pub(super) fn draw(frame: &mut Frame, area: Rect, findings: &Findings, theme: &Theme) {
    let Some(menu) = findings.menu.as_ref() else {
        return;
    };
    let entries = menu.choices.iter().map(|choice| entry(findings, choice));
    let entries: Vec<Entry> = entries.collect();
    draw_entries(frame, area, &entries, menu.cursor, theme);
}

/// The entries under their headings, scrolled to the cursor.
pub(super) fn draw_entries(
    frame: &mut Frame,
    area: Rect,
    entries: &[Entry],
    cursor: usize,
    theme: &Theme,
) {
    let mut lines = Vec::new();
    let mut at_cursor = 0;
    let mut heading = "";
    for (at, entry) in entries.iter().enumerate() {
        if entry.heading != heading {
            heading = entry.heading;
            lines.push(Line::styled(heading, theme.dim()));
        }
        let current = at == cursor;
        if current {
            at_cursor = lines.len();
        }
        lines.push(row(entry, current, theme));
    }
    let height = usize::from(area.height);
    let top = (at_cursor + 1).saturating_sub(height);
    let shown: Vec<Line> = lines.into_iter().skip(top).take(height).collect();
    frame.render_widget(Paragraph::new(shown), area);
}

fn entry(findings: &Findings, choice: &Choice) -> Entry {
    let label = match choice {
        Choice::Severity(severity) => severity.name(),
        Choice::Origin(origin) => origin.name(),
        Choice::Source(source) => source,
        Choice::Check(id) => {
            let check = findings.checks.get(id);
            check.map_or(id.as_str(), |check| &check.title)
        }
        Choice::Marked => "marked only",
    };
    Entry {
        heading: choice.heading(),
        checked: choice.checked(&findings.filter),
        label: label.to_owned(),
    }
}

fn row(entry: &Entry, current: bool, theme: &Theme) -> Line<'static> {
    let mark = if entry.checked { "[x]" } else { "[ ]" };
    let marker = if current {
        theme.chrome("▸")
    } else {
        " ".into()
    };
    let style = if current {
        theme.selected()
    } else {
        theme.text()
    };
    Line::styled(format!("{marker}{mark} {}", entry.label), style)
}
