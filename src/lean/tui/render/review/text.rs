//! Words, cuts and styles the tabs share.

use super::super::super::theme::Theme;
use super::super::super::view::wrap;
use super::super::super::*;
use crate::lean::code_review::Severity;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Cuts at the start, between graphemes, so that a file name and its line stay.
pub(super) fn fit_end(text: &str, width: usize, theme: &Theme) -> String {
    if text.width() <= width {
        return text.into();
    }
    let ellipsis = theme.glyphs().ellipsis;
    let room = width.saturating_sub(ellipsis.width());
    let mut used = 0;
    let mut start = text.len();
    for (at, grapheme) in text.grapheme_indices(true).rev() {
        used += grapheme.width();
        if used > room {
            break;
        }
        start = at;
    }
    let ellipsis = if width >= ellipsis.width() {
        ellipsis
    } else {
        ""
    };
    format!("{ellipsis}{}", &text[start..])
}

/// The first column of a line, which shows where the cursor is.
pub(in crate::lean::tui::render) fn marker(current: bool, theme: &Theme) -> String {
    match current {
        true => theme.chrome("▸"),
        false => " ".into(),
    }
}

/// The style of a line or field, by whether the cursor is on it.
pub(in crate::lean::tui::render) fn cursor_style(current: bool, theme: &Theme) -> Style {
    match current {
        true => theme.selected(),
        false => theme.text(),
    }
}

/// `text` cut to `width` columns and filled up to them.
pub(in crate::lean::tui::render) fn padded(text: &str, width: usize, theme: &Theme) -> String {
    let text = theme.fit(text, width);
    let gap = width.saturating_sub(text.width());
    text + &" ".repeat(gap)
}

/// The spans cut to `width` columns, and how many of these they take.
pub(super) fn cut(
    spans: Vec<Span<'static>>,
    width: usize,
    theme: &Theme,
) -> (Vec<Span<'static>>, usize) {
    let mut used = 0;
    let mut kept = Vec::new();
    for span in spans {
        let text = theme.fit(&span.content, width - used);
        used += text.width();
        kept.push(Span::styled(text, span.style));
    }
    (kept, used)
}

/// Text from outside as one line.
pub(super) fn one_line(text: &str, theme: &Theme) -> String {
    theme.clean(text).replace('\n', " ")
}

pub(super) fn wrapped(text: &str, width: u16) -> Vec<Line<'static>> {
    let lines = wrap(text, usize::from(width).max(1)).into_iter();
    lines.map(Line::from).collect()
}

/// The severity where a line has room for one letter.
pub(super) fn severity_letter(severity: Severity) -> String {
    severity.name()[..1].to_ascii_uppercase()
}

/// The colour a severity has everywhere on the screen.
pub(super) fn severity_style(severity: Severity, theme: &Theme) -> Style {
    match severity {
        Severity::Critical => theme.error(),
        Severity::High => theme.caution(),
        Severity::Medium => theme.warn(),
        Severity::Low => theme.dim(),
    }
}

/// A filled button; brackets make it one where there is no colour.
pub(super) fn button_label(text: &str, theme: &Theme) -> String {
    match theme.color {
        true => format!("  {text}  "),
        false => format!("[ {text} ]"),
    }
}
