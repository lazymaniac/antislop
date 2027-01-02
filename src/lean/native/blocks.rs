mod claude_quota;
mod matcher;
mod rejected;
mod reset;
mod shapes;
mod unrecognised;

use crate::config::ProviderKind;
use crate::lean::agent::persisted_error;
use matcher::matches_whole_shape;
pub(super) use rejected::rejected_request;
use reset::reset_at_ms;
#[cfg(test)]
use reset::{machine_iana_zone, reset_in_zone};
use shapes::Rule;
use std::iter;
use std::ops::RangeInclusive;
pub(super) use unrecognised::{error_mark, unrecognised_error};

/// The longest message that is matched, in characters after spacing is
/// collapsed. The longest sample is under 400 and a documented message under
/// 300; the rest is room for variable parts such as the response body and URL
/// of Codex's `unexpected status 503`. A longer message is no block, so one
/// message cannot keep the poll loop busy.
const MESSAGE_LIMIT: usize = 2_000;

const MOST_ROWS_OF_A_MESSAGE: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockCause {
    Quota,
    Login,
    CliMissing,
    StartFailed,
    Unavailable,
}

impl BlockCause {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Quota => "quota",
            Self::Login => "login",
            Self::CliMissing => "cli_missing",
            Self::StartFailed => "start_failed",
            Self::Unavailable => "unavailable",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        [
            Self::Quota,
            Self::Login,
            Self::CliMissing,
            Self::StartFailed,
            Self::Unavailable,
        ]
        .into_iter()
        .find(|cause| cause.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderBlock {
    pub(crate) cause: BlockCause,
    pub(crate) reason: String,
    pub(crate) resets_at_ms: Option<i64>,
}

impl ProviderBlock {
    pub(super) fn new(cause: BlockCause, message: &str) -> Self {
        Self {
            cause,
            reason: persisted_error(message),
            resets_at_ms: None,
        }
    }

    pub(crate) fn with_reset_as_of(mut self, now_ms: i64) -> Self {
        // Only a quota message is wholly the CLI's own limit message. Another
        // cause's text can come from a server, which must not set the block.
        if self.cause == BlockCause::Quota {
            self.resets_at_ms = reset_at_ms(&self.reason, now_ms);
        }
        self
    }
}

#[cfg(test)]
pub(crate) fn classify_screen(provider: ProviderKind, fresh_lines: &str) -> Option<ProviderBlock> {
    screen_blocks(provider, fresh_lines)
        .chain(rejected_request(provider, fresh_lines))
        .next()
        .map(|(block, _)| block)
}

/// Every rule the lines match, in table order, each with the index of the line
/// its last message ends on.
pub(super) fn screen_blocks(
    provider: ProviderKind,
    fresh_lines: &str,
) -> impl Iterator<Item = (ProviderBlock, usize)> {
    matched_blocks(provider, fresh_lines).map(|(block, rows)| (block, *rows.end()))
}

/// The quota messages that stand together at the end of `rows`, the last one
/// first, up to one whose first row is not `printed`. `rows` holds no blank
/// rows, so nothing stands between them.
pub(super) fn closing_quotas(
    provider: ProviderKind,
    rows: &str,
    printed: impl Fn(&str) -> bool,
) -> Vec<ProviderBlock> {
    let lines: Vec<&str> = rows.lines().collect();
    let mut end = lines.len();
    iter::from_fn(|| {
        let (block, rows) = matched_blocks(provider, &lines[..end].join("\n"))
            .find(|(block, rows)| block.cause == BlockCause::Quota && *rows.end() + 1 == end)?;
        end = *rows.start();
        printed(lines[end]).then_some(block)
    })
    .collect()
}

/// The quota message whose first row is the first of `rows`.
pub(super) fn quota_starting(provider: ProviderKind, rows: &[&str]) -> Option<ProviderBlock> {
    let rows = &rows[..rows.len().min(MOST_ROWS_OF_A_MESSAGE)];
    let end = rows.iter().position(|row| row.trim().is_empty());
    matched_blocks(provider, &rows[..end.unwrap_or(rows.len())].join("\n"))
        .find(|(block, rows)| block.cause == BlockCause::Quota && *rows.start() == 0)
        .map(|(block, _)| block)
}

fn matched_blocks(
    provider: ProviderKind,
    fresh_lines: &str,
) -> impl Iterator<Item = (ProviderBlock, RangeInclusive<usize>)> {
    let lines: Vec<&str> = fresh_lines.lines().collect();
    let messages: Vec<Vec<Reading>> = (0..lines.len())
        .map(|index| readings_of_a_message_within_limit(provider, &lines[index..]))
        .collect();
    shapes::rules_for(provider)
        .iter()
        .filter_map(move |Rule(cause, shapes)| {
            let (first, others) = shapes.split_first()?;
            let (message, mut rows) = newest_match_and_its_lines(&messages, first)?;
            for shape in others {
                let other = newest_match_and_its_lines(&messages, shape)?.1;
                rows = *rows.start().min(other.start())..=*rows.end().max(other.end());
            }
            Some((ProviderBlock::new(*cause, message), rows))
        })
}

fn newest_match_and_its_lines<'a>(
    messages: &'a [Vec<Reading>],
    shape: &str,
) -> Option<(&'a str, RangeInclusive<usize>)> {
    messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(start, readings)| {
            let shorter = readings
                .iter()
                .position(|reading| matches_whole_shape(shape, &reading.matched))?;
            let end = start + readings.len() - 1 - shorter;
            Some((readings[shorter].shown.as_str(), start..=end))
        })
}

pub(crate) fn classify_pi(error: &str) -> Option<ProviderBlock> {
    let unwrapped = message_inside_http_error(error);
    let message = collapsed_within_limit(unwrapped.as_deref().unwrap_or(error))?;
    shapes::PI
        .iter()
        .chain(shapes::PI_LOCAL_MEMORY)
        .find(|Rule(_, shapes)| {
            shapes
                .iter()
                .all(|shape| matches_whole_shape(shape, &message))
        })
        .map(|Rule(cause, _)| ProviderBlock::new(*cause, error.trim()))
}

fn message_inside_http_error(error: &str) -> Option<String> {
    let (status, body) = error.trim().split_once(": ")?;
    status.parse::<u16>().ok()?;
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    body["message"].as_str().map(str::to_owned)
}

struct Reading {
    shown: String,
    matched: String,
}

fn readings_of_a_message_within_limit(provider: ProviderKind, lines: &[&str]) -> Vec<Reading> {
    wrapped_readings_longest_first(provider, lines)
        .into_iter()
        .map(|shown| collapsed_within_limit(&shown).map(|matched| Reading { shown, matched }))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

fn wrapped_readings_longest_first(provider: ProviderKind, lines: &[&str]) -> Vec<String> {
    let rows: Vec<String> = message_rows(provider, lines)
        .take(MOST_ROWS_OF_A_MESSAGE)
        .collect();
    (1..=rows.len())
        .rev()
        .map(|count| rows[..count].join(" "))
        .collect()
}

fn message_rows(provider: ProviderKind, lines: &[&str]) -> impl Iterator<Item = String> {
    let text = move |line: &str| {
        let line = line.trim();
        if provider == ProviderKind::Gemini {
            line.trim_matches('│').trim().to_owned()
        } else {
            line.to_owned()
        }
    };
    lines
        .split_first()
        .into_iter()
        .flat_map(move |(first, below)| {
            let first = text(first);
            let start = first.clone();
            let wrapped = below
                .iter()
                .map_while(move |line| continuation(provider, &start, line, text(line)));
            iter::once(first).chain(wrapped)
        })
}

/// The text a row adds to the message that starts with `first`. A marked message
/// goes on in indented rows, and OpenCode's in the rows of its bordered box.
fn continuation(provider: ProviderKind, first: &str, line: &str, text: String) -> Option<String> {
    if first.starts_with('┃') {
        let bordered = text.strip_prefix('┃')?.trim();
        return (!bordered.is_empty()).then(|| bordered.to_owned());
    }
    let unindented = provider == ProviderKind::Codex;
    let goes_on = first.starts_with(['⎿', '■', '∷', 'ℹ'])
        && (unindented || line.starts_with(char::is_whitespace))
        && !ends_wrapped_message(&text);
    goes_on.then_some(text)
}

fn ends_wrapped_message(line: &str) -> bool {
    line.is_empty()
        || line.starts_with([
            '⎿', '■', '⏺', '∷', '⚠', '•', '◦', '└', '─', '❯', '›', '✻', '>',
        ])
}

fn collapsed_within_limit(message: &str) -> Option<String> {
    let text = collapse_spacing_and_apostrophes(message);
    text.chars().nth(MESSAGE_LIMIT).is_none().then_some(text)
}

fn collapse_spacing_and_apostrophes(message: &str) -> String {
    message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('’', "'")
}

#[cfg(test)]
mod limit_tests;
#[cfg(test)]
mod spend_tests;
#[cfg(test)]
mod tests;
