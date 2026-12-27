//! One row in full: the whole reason of a check or a skipped file.

use super::super::super::super::review::{CheckMeta, Coverage, CoverageLine, Findings, Item};
use super::super::super::super::review::{ReviewInfo, Skipped};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::detail::draw_paragraphs;
use super::super::rows::count;
use super::row::state_look;
use crate::lean::code_review::CheckStatus;
use std::collections::BTreeMap;

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    coverage: &mut Coverage,
    held: (&ReviewInfo, &Findings),
    theme: &Theme,
) {
    let (review, findings) = held;
    let paragraphs = paragraphs(coverage, review, &findings.checks, theme);
    if let Some(scroll) = coverage.open.as_mut() {
        draw_paragraphs(frame, area, &paragraphs, scroll);
    }
}

fn paragraphs(
    coverage: &Coverage,
    review: &ReviewInfo,
    titles: &BTreeMap<String, CheckMeta>,
    theme: &Theme,
) -> Vec<(String, Style)> {
    let Some(CoverageLine::Row(group, row)) = coverage.current() else {
        return Vec::new();
    };
    match &coverage.index.groups[group].rows[row].item {
        Item::Check { at } => {
            let check = &review.results[*at];
            let mut said = judged(&check.check, check.status, &check.note, titles, theme);
            if check.files_left > 0 {
                let left = format!("{} left", count(check.files_left, "file"));
                said.push((left, theme.warning()));
            }
            said
        }
        Item::InFile(found) => judged(&found.check, found.status, &found.note, titles, theme),
        Item::Skipped(at) => left_out(&coverage.skipped, *at, theme),
    }
}

fn judged(
    check: &str,
    status: CheckStatus,
    note: &str,
    titles: &BTreeMap<String, CheckMeta>,
    theme: &Theme,
) -> Vec<(String, Style)> {
    let title = titles.get(check).map_or(check, |known| &known.title);
    let (_, word, _, style) = state_look(status, theme);
    described(title, (word, style), note, theme)
}

fn left_out(skipped: &Skipped, at: usize, theme: &Theme) -> Vec<(String, Style)> {
    let Skipped::Listed(files) = skipped else {
        return Vec::new();
    };
    let file = &files[at];
    let word = if file.unreadable {
        ("unreadable", theme.warning())
    } else {
        ("skipped", theme.metadata())
    };
    described(&file.path, word, &file.reason, theme)
}

fn described(
    title: &str,
    (word, style): (&str, Style),
    reason: &str,
    theme: &Theme,
) -> Vec<(String, Style)> {
    let reason = match reason {
        "" => "No reason was recorded.".into(),
        reason => theme.clean(reason),
    };
    vec![
        (theme.clean(title), theme.title()),
        (word.to_owned(), style),
        (reason, theme.text()),
    ]
}
