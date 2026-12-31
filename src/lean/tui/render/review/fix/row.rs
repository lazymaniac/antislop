//! One finding of the Fix tab, without the cursor's column.

use super::super::super::super::Span;
use super::super::super::super::review::{Finding, FixLine, ReviewScreen};
use super::super::super::super::theme::Theme;
use super::super::super::super::view::wrap;
use super::super::row::{NARROW, Spans, mark_style, path_spans};
use super::super::text::{fit_end, severity_letter, severity_style};
use crate::lean::code_review::Outcome;
use unicode_width::UnicodeWidthStr;

/// The fewest columns a place keeps beside the words behind it.
const PLACE: usize = 12;

pub(super) fn finding_row(
    screen: &ReviewScreen,
    line: FixLine,
    width: usize,
    theme: &Theme,
) -> Spans {
    let rows = &screen.findings.listing.rows;
    let narrow = width + 1 < NARROW;
    match line {
        FixLine::Marked(row) => marked(&rows[row], (width, narrow), theme),
        FixLine::Started(row) => started(&rows[row], (width, narrow), theme),
        _ => Vec::new(),
    }
}

/// A finding of the new selection, which says when an earlier fix did not
/// solve it.
fn marked(finding: &Finding, (width, narrow): (usize, bool), theme: &Theme) -> Spans {
    let before = before(finding.outcome);
    let severity = severity_style(finding.severity, theme);
    if narrow {
        let letter = severity_letter(finding.severity);
        let word = before.map_or(" ", |(_, short)| short);
        let head = vec![
            Span::styled("[x]", mark_style(true, theme)),
            Span::styled(format!("{letter}{word} "), severity),
        ];
        return placed(head, finding, width, theme);
    }
    let (mark, word) = marked_head(finding);
    let head = mark.width() + word.width();
    let (tail, style) = match before {
        Some((long, _)) => (long, theme.err()),
        None => (finding.check.as_str(), theme.dim()),
    };
    let spans = vec![
        Span::styled(mark, mark_style(true, theme)),
        Span::styled(word, severity),
    ];
    match room_beside(head, tail, width) {
        Some(room) => {
            let mut spans = placed(spans, finding, head + room, theme);
            spans.push(Span::styled(format!("  {tail}"), style));
            spans
        }
        None => placed(spans, finding, width, theme),
    }
}

/// The words for what an earlier fix left of a finding, and their short form.
fn before(outcome: Option<Outcome>) -> Option<(&'static str, &'static str)> {
    match outcome {
        Some(Outcome::Failing) => Some(("still failing before", " fail")),
        Some(Outcome::Left) => Some(("left before", " left")),
        _ => None,
    }
}

/// The columns up to the severity, the cursor's one included.
pub(super) fn mark_width(width: u16) -> u16 {
    if usize::from(width) < NARROW { 4 } else { 7 }
}

/// The mark and the severity.
fn marked_head(finding: &Finding) -> (&'static str, String) {
    ("  [x]", format!(" {:<8} ", finding.severity.name()))
}

/// The columns a place gets while `tail` keeps its room behind it; `None` when
/// that is too few.
fn room_beside(head: usize, tail: &str, width: usize) -> Option<usize> {
    let room = width.saturating_sub(head + tail.width() + 2);
    (room >= PLACE).then_some(room)
}

/// A finding that was sent to a fix, with its state in words.
fn started(finding: &Finding, (width, narrow): (usize, bool), theme: &Theme) -> Spans {
    let (mark, long, short) = state(finding.outcome);
    let head = if narrow {
        format!("{mark} {short} ")
    } else {
        format!("  {mark} {long:<14} ")
    };
    let style = match finding.outcome {
        Some(Outcome::Waiting | Outcome::Fixing | Outcome::Checking) => theme.accent(),
        Some(Outcome::Failing) => theme.error(),
        Some(Outcome::Left) => theme.warn(),
        Some(Outcome::Fixed) | None => theme.ok(),
    };
    placed(vec![Span::styled(head, style)], finding, width, theme)
}

/// `head` and the place behind it, which keeps its end.
fn placed(mut head: Spans, finding: &Finding, width: usize, theme: &Theme) -> Spans {
    let used: usize = head.iter().map(|span| span.content.width()).sum();
    let room = width.saturating_sub(used);
    head.extend(path_spans(
        &fit_end(&finding.location(), room, theme),
        theme,
    ));
    head
}

/// The rows under a finding's own: the whole reason of a started fix, or the
/// words of an earlier fix that its row had no room for. A narrow terminal has
/// room for neither.
pub(super) fn text_under(
    screen: &ReviewScreen,
    line: FixLine,
    width: usize,
    theme: &Theme,
) -> Vec<String> {
    let rows = &screen.findings.listing.rows;
    match line {
        _ if width < NARROW => Vec::new(),
        FixLine::Marked(row) => words_below(&rows[row], width).into_iter().collect(),
        FixLine::Started(row) => reason_rows(screen, &rows[row], width, theme),
        _ => Vec::new(),
    }
}

fn words_below(finding: &Finding, width: usize) -> Option<String> {
    let (words, _) = before(finding.outcome)?;
    // The finding's row is without the cursor's column.
    let (mark, severity) = marked_head(finding);
    let beside = room_beside(mark.width() + severity.width(), words, width - 1);
    beside.is_none().then(|| format!("      {words}"))
}

fn reason_rows(
    screen: &ReviewScreen,
    finding: &Finding,
    width: usize,
    theme: &Theme,
) -> Vec<String> {
    let reason = theme.clean(reason(screen, finding));
    if reason.is_empty() {
        return Vec::new();
    }
    let rows = wrap(&reason, width - 5).into_iter();
    rows.map(|row| format!("    {row}")).collect()
}

/// The mark, the word and the short word of an outcome.
fn state(outcome: Option<Outcome>) -> (char, &'static str, &'static str) {
    match outcome {
        Some(Outcome::Waiting) => ('~', "waiting", "wait"),
        Some(Outcome::Fixing) => ('~', "fixing", "fix"),
        Some(Outcome::Checking) => ('~', "checking again", "chk"),
        Some(Outcome::Failing) => ('x', "STILL FAILING", "FAIL"),
        Some(Outcome::Left) => ('-', "left", "left"),
        Some(Outcome::Fixed) | None => ('+', "fixed", "done"),
    }
}

/// What the daemon noted, else that the plan of the fix needs the user.
fn reason<'a>(screen: &ReviewScreen, finding: &'a Finding) -> &'a str {
    let session = finding.fix.as_ref();
    let waits = session.is_some_and(|fix| screen.fix.waiting.contains(&fix.conversation));
    if finding.outcome_note.is_empty() && finding.in_fix() && waits {
        "the fix plan waits for you"
    } else {
        &finding.outcome_note
    }
}
