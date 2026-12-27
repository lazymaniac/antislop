//! Words and cuts the findings views share.

use super::super::super::review::Finding;
use super::super::super::theme::Theme;
use crate::lean::code_review::Outcome;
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

/// How far a fix of the finding came; nothing when it was never sent to one.
pub(super) fn outcome_word(finding: &Finding) -> Option<&'static str> {
    match finding.outcome? {
        Outcome::Waiting | Outcome::Fixing | Outcome::Checking => Some("in fix"),
        Outcome::Failing => Some("failing"),
        Outcome::Left => Some("left"),
        Outcome::Fixed => None,
    }
}
