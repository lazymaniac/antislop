//! Everything about the finding under the cursor, wrapped and scrolled.

use super::super::super::review::{
    Detail, Finding, FindingText, Findings, Hit, ReviewScreen, title_of,
};
use super::super::super::theme::{Paragraphs, Theme, wrapped_rows};
use super::super::super::*;
use super::roomy;
use super::text::severity_style;
use crate::lean::code_review::{FindingState, Origin};
use ratatui::layout::Margin;
use ratatui::widgets::Padding;

/// Texts with the style of each.
pub(super) type Texts = Vec<(String, Style)>;

/// Returns the checkbox of the drawn finding.
pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    findings: &mut Findings,
    theme: &Theme,
) -> Option<(Rect, Hit)> {
    let Some(finding) = findings.current() else {
        let hint = vec![("Move to a finding to see it.".to_owned(), theme.dim())];
        draw_paragraphs(frame, area, hint, &mut 0, theme);
        return None;
    };
    let markable = finding.markable();
    let paragraphs = paragraphs(findings, &findings.detail, finding, theme);
    let scroll = &mut findings.detail.scroll;
    let inside = draw_paragraphs(frame, area, paragraphs, scroll, theme);
    let shown = markable && *scroll == 0;
    shown.then(|| (mark_area(inside), Hit::Mark(findings.at)))
}

/// Where the first row has the checkbox, behind the marker of a pane that has
/// the keys.
fn mark_area(inside: Rect) -> Rect {
    Rect::new(inside.x, inside.y, 6, 1).intersection(inside)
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
    let inside = draw_paragraphs(frame, area, paragraphs, &mut detail.scroll, theme);
    let shown = finding.markable() && detail.scroll == 0;
    if let Some(at) = screen.fix_cursor(&screen.fix_lines()).filter(|_| shown) {
        screen.hits.push((mark_area(inside), Hit::Mark(at)));
    }
}

/// Wrapped from `scroll`, which stops at the last full view. Where there is
/// room, the texts stand on a card with a free row before each heading. Returns
/// where the texts are.
pub(super) fn draw_paragraphs(
    frame: &mut Frame,
    area: Rect,
    mut paragraphs: Texts,
    scroll: &mut usize,
    theme: &Theme,
) -> Rect {
    let spaced = roomy(frame.area());
    let inside = if spaced {
        card(frame, area, theme)
    } else {
        area
    };
    if !spaced {
        paragraphs.retain(|(text, _)| !text.is_empty());
    }
    let width = usize::from(inside.width);
    let height = usize::from(inside.height);
    let wanted = scroll.saturating_add(height);
    let rows = paragraphs.iter().flat_map(|(text, style)| {
        wrapped_rows([text.as_str()], width, Paragraphs::Split).map(move |row| (row, *style))
    });
    // One more tells whether anything is left below.
    let mut rows: Vec<_> = rows.take(wanted.saturating_add(1)).collect();
    let more = rows.len() > wanted;
    rows.truncate(wanted);
    *scroll = (*scroll).min(rows.len().saturating_sub(height));
    let above = *scroll > 0;
    let shown = rows.into_iter().skip(*scroll);
    let lines: Vec<Line> = shown.map(|(row, style)| Line::styled(row, style)).collect();
    frame.render_widget(Paragraph::new(lines), inside);
    if spaced {
        draw_ends(frame, inside, (above, more), theme);
    }
    inside
}

/// Fills `area` as a card and returns the room inside. Without colour a line
/// sets it apart.
pub(super) fn card(frame: &mut Frame, area: Rect, theme: &Theme) -> Rect {
    if theme.color {
        frame.buffer_mut().set_style(area, theme.card());
        return area.inner(Margin::new(2, 1));
    }
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_set(theme.borders())
        .border_style(theme.separator(false))
        .padding(Padding::horizontal(1));
    let inside = block.inner(area);
    frame.render_widget(block, area);
    inside
}

/// Says beside the text that there is more of it above or below.
fn draw_ends(frame: &mut Frame, inside: Rect, (above, below): (bool, bool), theme: &Theme) {
    let column = inside.right();
    if inside.is_empty() || column >= frame.area().right() {
        return;
    }
    let ends = [(above, "↑", inside.y), (below, "↓", inside.bottom() - 1)];
    for (_, arrow, row) in ends.into_iter().filter(|(shown, ..)| *shown) {
        let arrow = theme.chrome(arrow);
        let buffer = frame.buffer_mut();
        buffer[(column, row)]
            .set_symbol(&arrow)
            .set_style(theme.accent());
    }
}

fn paragraphs(findings: &Findings, detail: &Detail, finding: &Finding, theme: &Theme) -> Texts {
    let check = title_of(&findings.checks, &finding.check);
    let marker = if detail.focus {
        theme.chrome("▸ ")
    } else {
        String::new()
    };
    let severity = severity_style(finding.severity, theme);
    let bold = theme.title().add_modifier(Modifier::BOLD);
    let mut paragraphs = vec![
        (marker + &head(findings, finding), severity),
        (check.to_owned(), bold),
        (origin(finding).to_owned(), theme.dim()),
        (finding.location(), theme.accent()),
    ];
    if !finding.also.is_empty() {
        let others = finding.also.iter();
        let others: Vec<&str> = others.map(|id| title_of(&findings.checks, id)).collect();
        let also = format!("Also found by: {}", others.join(", "));
        paragraphs.insert(2, (also, theme.dim()));
    }
    paragraphs.extend(texts(detail, finding, theme));
    paragraphs
}

/// The mark and the severity.
fn head(findings: &Findings, finding: &Finding) -> String {
    let mark = match finding.outcome_word() {
        _ if finding.state == FindingState::Outside => "outside the scope",
        Some("in fix") => "in fix",
        _ if findings.marks.shown(finding) => "[x]",
        _ => "[ ]",
    };
    let failed = finding.outcome_word().filter(|_| !finding.in_fix());
    let failed = failed.map_or_else(String::new, |word| format!("  {word}"));
    format!("{mark} {}{failed}", finding.severity.name())
}

fn origin(finding: &Finding) -> &'static str {
    match finding.origin {
        _ if not_tested(finding) => "judged, but a second agent could not test it",
        Origin::Judged => "judged, confirmed by a second agent",
        Origin::Measured => "measured",
        Origin::Command => "command",
    }
}

/// Whether the note of `finding` says why it could not be tested; a fix writes
/// its own.
fn not_tested(finding: &Finding) -> bool {
    finding.state == FindingState::NotChecked && finding.outcome.is_none()
}

/// The long texts, or what stands in for them while they are not here.
fn texts(detail: &Detail, finding: &Finding, theme: &Theme) -> Texts {
    let held = detail.text.as_ref().filter(|text| text.id == finding.id);
    if let Some(text) = held {
        let note = if not_tested(finding) {
            "Why it could not be tested"
        } else {
            "Fix"
        };
        return sections(text, note, theme);
    }
    let failed = detail.failed.as_ref().filter(|(id, _)| *id == finding.id);
    let waiting = match failed {
        Some((_, reason)) => (format!("{reason}\nEnter reads it again."), theme.err()),
        None => (theme.chrome("Reading the finding…"), theme.dim()),
    };
    vec![free_row(), waiting]
}

/// Left out where there is no room for it.
pub(super) fn free_row() -> (String, Style) {
    (String::new(), Style::default())
}

/// `note` is what the outcome note is called.
fn sections(text: &FindingText, note: &str, theme: &Theme) -> Texts {
    let section = |name: &str, body: &str| {
        let body = if body.is_empty() { "none" } else { body };
        [
            free_row(),
            (name.to_owned(), theme.accent().add_modifier(Modifier::BOLD)),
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
        sections.extend(section(note, &text.outcome_note));
    }
    sections
}
