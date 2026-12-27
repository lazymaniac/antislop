//! The list of groups and findings. Only the lines in view are made.

use super::super::super::review::{Findings, ReviewInfo};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::empty::empty_text;
use super::row::line_text;
use super::text::{cursor_style, marker, padded, wrapped};

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    findings: &mut Findings,
    review: &ReviewInfo,
    theme: &Theme,
) {
    findings.height = usize::from(area.height);
    if findings.index.lines.is_empty() {
        let text = theme.chrome(&empty_text(findings, review));
        let lines = wrapped(&text, area.width);
        frame.render_widget(Paragraph::new(lines).style(theme.text()), area);
        return;
    }
    let lines = findings.index.lines.len();
    findings.top = in_view(findings.top, findings.at, findings.height, lines);
    let lines = visible(findings, area.width, theme);
    frame.render_widget(Paragraph::new(lines), area);
}

/// The first line to draw, so that line `at` of `lines` is among `height`.
pub(super) fn in_view(top: usize, at: usize, height: usize, lines: usize) -> usize {
    let below = (at + 1).saturating_sub(height);
    let last = lines.saturating_sub(height);
    top.min(at).max(below).min(last)
}

/// The lines from the first one in view, as many as the list has room for.
fn visible(findings: &Findings, width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let lines = findings.index.lines.iter().enumerate();
    let lines = lines.skip(findings.top).take(findings.height);
    lines
        .map(|(at, &line)| {
            let current = at == findings.at;
            let text = line_text(findings, line, width, theme);
            let text = marker(current && !findings.reading(), theme) + &text;
            let style = cursor_style(current, theme);
            Line::styled(padded(&text, width, theme), style)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::review::{Finding, Page};
    use serde_json::json;

    fn listed(count: u32) -> Findings {
        let row = |number: u32| -> Finding {
            serde_json::from_value(json!({
                "id": format!("id{number}"), "number": number, "check": "R053",
                "origin": "judged", "severity": "high", "state": "open",
                "path": "a.rs", "line": number, "marked": false,
                "outcome": null, "revision": 1
            }))
            .unwrap()
        };
        let mut findings = Findings::default();
        let rows = (1..=count).map(row).collect();
        findings.merge(Page {
            findings: rows,
            more: false,
        });
        findings.height = 20;
        findings
    }

    #[test]
    fn the_drawn_rows_follow_the_viewport_and_not_the_findings() {
        let theme = Theme::new(true, false);
        for count in [30, 2500, 25_000] {
            assert_eq!(visible(&listed(count), 80, &theme).len(), 20, "{count}");
        }
        assert_eq!(visible(&listed(3), 80, &theme).len(), 4);
    }
}
