//! What the row of the written summary says: whether there is one, and where it
//! is or why there is none.

use super::super::super::super::review::PartInfo;
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::words::short_reason;
use crate::lean::store::PartState;

pub(super) const SUMMARY_TITLE: &str = "Written summary";

/// Whether the summary was written, as the state column says it.
pub(super) fn summary_look(
    part: &PartInfo,
    theme: &Theme,
) -> (&'static str, &'static str, &'static str, Style) {
    match part.state {
        PartState::Done => ("✓", "written", "ok", theme.ok()),
        _ => {
            let style = theme.warning().add_modifier(Modifier::BOLD);
            ("?", "not written", "?", style)
        }
    }
}

/// Where a written summary is, or why there is none.
pub(super) fn said_of_summary(part: &PartInfo) -> &str {
    match (part.state, &part.reason) {
        (PartState::Done, _) => "shown in the conversation",
        (_, Some(reason)) => short_reason(reason),
        _ => "not run yet",
    }
}
