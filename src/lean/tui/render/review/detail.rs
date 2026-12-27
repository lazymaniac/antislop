//! Everything about the finding under the cursor, wrapped and scrolled.

use super::super::super::review::{Detail, Finding, FindingText, Findings, ReviewScreen};
use super::super::super::theme::{Paragraphs, Theme, wrapped_rows};
use super::super::super::*;
use super::text::outcome_word;
use crate::lean::code_review::{FindingState, Origin};

pub(super) fn draw(frame: &mut Frame, area: Rect, findings: &mut Findings, theme: &Theme) {
    let Some(finding) = findings.current() else {
        let hint = theme.fit("Move to a finding to see it.", usize::from(area.width));
        frame.render_widget(Paragraph::new(hint).style(theme.dim()), area);
        return;
    };
    let paragraphs = paragraphs(findings, &findings.detail, finding, theme);
    draw_paragraphs(frame, area, &paragraphs, &mut findings.detail.scroll);
}

/// The finding opened on the Fix tab, with what was read of it there.
pub(super) fn draw_opened(
    frame: &mut Frame,
    area: Rect,
    screen: &mut ReviewScreen,
    finding: &Finding,
    theme: &Theme,
) {
    let detail = &mut screen.fix.detail;
    let paragraphs = paragraphs(&screen.findings, detail, finding, theme);
    draw_paragraphs(frame, area, &paragraphs, &mut detail.scroll);
}

/// Wrapped from `scroll`, which stops at the last full view.
pub(super) fn draw_paragraphs(
    frame: &mut Frame,
    area: Rect,
    paragraphs: &[(String, Style)],
    scroll: &mut usize,
) {
    let width = usize::from(area.width);
    let height = usize::from(area.height);
    let wanted = scroll.saturating_add(height);
    let rows = paragraphs.iter().flat_map(|(text, style)| {
        wrapped_rows([text.as_str()], width, Paragraphs::Split).map(move |row| (row, *style))
    });
    let rows: Vec<_> = rows.take(wanted).collect();
    *scroll = (*scroll).min(rows.len().saturating_sub(height));
    let shown = rows.into_iter().skip(*scroll);
    let lines: Vec<Line> = shown.map(|(row, style)| Line::styled(row, style)).collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn paragraphs(
    findings: &Findings,
    detail: &Detail,
    finding: &Finding,
    theme: &Theme,
) -> Vec<(String, Style)> {
    let check = findings.checks.get(&finding.check);
    let check = check.map_or(finding.check.as_str(), |check| &check.title);
    let marker = if detail.focus {
        theme.chrome("▸ ")
    } else {
        String::new()
    };
    let mut paragraphs = vec![
        (marker + &head(findings, finding), theme.title()),
        (check.to_owned(), theme.title()),
        (origin(finding.origin).to_owned(), theme.dim()),
        (finding.location(), theme.text()),
    ];
    paragraphs.extend(texts(detail, finding, theme));
    paragraphs
}

/// The mark and the severity.
fn head(findings: &Findings, finding: &Finding) -> String {
    let mark = match outcome_word(finding) {
        _ if finding.state == FindingState::Outside => "outside the scope",
        Some("in fix") => "in fix",
        _ if findings.marks.shown(finding) => "[x]",
        _ => "[ ]",
    };
    let failed = outcome_word(finding).filter(|_| !finding.in_fix());
    let failed = failed.map_or_else(String::new, |word| format!("  {word}"));
    format!("{mark} {}{failed}", finding.severity.name())
}

fn origin(origin: Origin) -> &'static str {
    match origin {
        Origin::Judged => "judged, confirmed by a second agent",
        Origin::Measured => "measured",
        Origin::Command => "command",
    }
}

/// The long texts, or what stands in for them while they are not here.
fn texts(detail: &Detail, finding: &Finding, theme: &Theme) -> Vec<(String, Style)> {
    let held = detail.text.as_ref().filter(|text| text.id == finding.id);
    if let Some(text) = held {
        return sections(text, theme);
    }
    let failed = detail.failed.as_ref().filter(|(id, _)| *id == finding.id);
    let waiting = match failed {
        Some((_, reason)) => (format!("{reason}\nEnter reads it again."), theme.err()),
        None => (theme.chrome("Reading the finding…"), theme.dim()),
    };
    vec![waiting]
}

fn sections(text: &FindingText, theme: &Theme) -> Vec<(String, Style)> {
    let section = |name: &str, body: &str| {
        let body = if body.is_empty() { "none" } else { body };
        [
            (name.to_owned(), theme.accent()),
            (body.to_owned(), theme.text()),
        ]
    };
    let mut sections = [
        section("Problem", &text.problem),
        section("Evidence", &text.evidence),
        section("Suggested fix", &text.suggestion),
    ]
    .concat();
    if !text.outcome_note.is_empty() {
        sections.extend(section("Fix", &text.outcome_note));
    }
    sections
}
