//! The filter menu in place of the list, scrolled to its cursor.

use super::super::super::review::{Choice, Findings};
use super::super::super::theme::Theme;
use super::super::super::*;

pub(super) fn draw(frame: &mut Frame, area: Rect, findings: &Findings, theme: &Theme) {
    let Some(menu) = findings.menu.as_ref() else {
        return;
    };
    let mut lines = Vec::new();
    let mut at_cursor = 0;
    let mut heading = "";
    for (at, choice) in menu.choices.iter().enumerate() {
        if choice.heading() != heading {
            heading = choice.heading();
            lines.push(Line::styled(heading, theme.dim()));
        }
        let current = at == menu.cursor;
        if current {
            at_cursor = lines.len();
        }
        lines.push(row(findings, choice, current, theme));
    }
    let height = usize::from(area.height);
    let top = (at_cursor + 1).saturating_sub(height);
    let shown: Vec<Line> = lines.into_iter().skip(top).take(height).collect();
    frame.render_widget(Paragraph::new(shown), area);
}

fn row(findings: &Findings, choice: &Choice, current: bool, theme: &Theme) -> Line<'static> {
    let mark = if choice.checked(&findings.filter) {
        "[x]"
    } else {
        "[ ]"
    };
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
    Line::styled(format!("{marker}{mark} {label}"), style)
}
