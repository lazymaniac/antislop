//! Words, cuts and styles the tabs share.

use super::super::super::review::Finding;
use super::super::super::theme::Theme;
use super::super::super::view::wrap;
use super::super::super::*;
use crate::lean::code_review::{Outcome, Severity};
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
pub(super) fn marker(current: bool, theme: &Theme) -> String {
    match current {
        true => theme.chrome("▸"),
        false => " ".into(),
    }
}

/// The style of a line or field, by whether the cursor is on it.
pub(super) fn cursor_style(current: bool, theme: &Theme) -> Style {
    match current {
        true => theme.selected(),
        false => theme.text(),
    }
}

/// `text` cut to `width` columns and filled up to them.
pub(super) fn padded(text: &str, width: usize, theme: &Theme) -> String {
    let text = theme.fit(text, width);
    let gap = width.saturating_sub(text.width());
    text + &" ".repeat(gap)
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

/// How far a fix of the finding came; nothing when it was never sent to one.
pub(super) fn outcome_word(finding: &Finding) -> Option<&'static str> {
    match finding.outcome? {
        Outcome::Waiting | Outcome::Fixing | Outcome::Checking => Some("in fix"),
        Outcome::Failing => Some("failing"),
        Outcome::Left => Some("left"),
        Outcome::Fixed => None,
    }
}
