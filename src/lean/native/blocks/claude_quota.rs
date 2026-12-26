//! The variable parts of Claude's spend-limit and credit-balance messages.

use super::matcher::{WINDOW_NAMES, hole_accepts, matches_whole_shape};

/// How to get the limit raised, as the errors page words it.
const ADVICE: [&str; 5] = [
    " · raise it at {usage_page}",
    " · ask your admin for a higher limit",
    " · visit {usage_page} to raise it",
    " · ask your admin to raise it at {usage_page}",
    " · an org owner or channel manager can raise it in the channel's Claude settings",
];

/// What can follow the advice, besides a reset: the row the CLI draws below the
/// message.
const NOTES: [&str; 4] = [
    " /upgrade to increase your usage limit.",
    " /usage-credits to adjust your monthly spend limit.",
    " /usage-credits to request more usage from your admin.",
    " Your admin can enable extra usage at {usage_page}.",
];

/// How the errors page words the reset of the plan window that ran out.
const RESET_OPENINGS: [&str; 2] = [" · your ", " Your "];

const BILLING_PAGES: [&str; 2] = [
    "https://platform.claude.com/settings/billing",
    "https://platform.claude.com/spending/billing",
];

pub(super) fn accepts(kind: &str, value: &str) -> bool {
    match kind {
        "spend_message" => is_spend_message(value),
        "usage_page" => names_usage_page(value),
        "billing_page" => BILLING_PAGES.contains(&value),
        _ => false,
    }
}

/// What follows `You've hit your `: the limit, then optionally the advice, then
/// optionally a note. It is read once from the left, not by trying every place a
/// part could end, which takes seconds for text that repeats a part's words.
fn is_spend_message(message: &str) -> bool {
    let Some(rest) = after_spend_limit(message) else {
        return false;
    };
    let rest = ADVICE
        .iter()
        .find_map(|advice| after_advice(rest, advice))
        .unwrap_or(rest);
    rest.is_empty() || is_note(rest)
}

/// Usage-based billing says `usage limit` where other plans say `spend limit`.
fn after_spend_limit(message: &str) -> Option<&str> {
    let owners = [
        "monthly",
        "individual",
        "org's monthly",
        "channel's monthly",
    ];
    message.strip_prefix("team's shared budget").or_else(|| {
        let limit = owners
            .iter()
            .find_map(|owner| message.strip_prefix(owner))?;
        limit
            .strip_prefix(" spend limit")
            .or_else(|| limit.strip_prefix(" usage limit"))
    })
}

/// The text after `advice`, whose usage page is one word of `text`.
fn after_advice<'a>(text: &'a str, advice: &str) -> Option<&'a str> {
    let Some((before, behind)) = advice.split_once("{usage_page}") else {
        return text.strip_prefix(advice);
    };
    let text = text.strip_prefix(before)?;
    let (page, rest) = text.split_at(text.find(' ').unwrap_or(text.len()));
    rest.strip_prefix(behind).filter(|_| names_usage_page(page))
}

fn is_note(text: &str) -> bool {
    NOTES.iter().any(|note| matches_whole_shape(note, text))
        || RESET_OPENINGS
            .iter()
            .filter_map(|opening| text.strip_prefix(opening))
            .any(is_window_reset)
}

/// The window, its reset time and optionally the time's zone. The zone is taken
/// off the end first, so that the time has one place to end.
fn is_window_reset(text: &str) -> bool {
    let reset = WINDOW_NAMES
        .iter()
        .find_map(|name| text.strip_prefix(name)?.strip_prefix("limit resets "));
    reset.is_some_and(|reset| {
        let time = reset
            .strip_suffix(')')
            .and_then(|named| named.rsplit_once(" ("))
            .filter(|(_, zone)| hole_accepts("zone", zone))
            .map_or(reset, |(time, _)| time);
        hole_accepts("possibly_dated_time", time)
    })
}

fn names_usage_page(value: &str) -> bool {
    value == "clau.de/usage-credits"
        || value
            .strip_prefix("https://")
            .is_some_and(|address| hole_accepts("name", address))
}

#[cfg(test)]
mod tests {
    use super::super::tests::assert_unrecognized;
    use super::super::{BlockCause, screen_blocks};
    use crate::config::ProviderKind;

    fn wrapped(message: &str) -> String {
        let characters: Vec<char> = message.chars().collect();
        let rows: Vec<String> = characters.chunks(120).map(String::from_iter).collect();
        rows.join("\n  ")
    }

    #[test]
    fn repeating_the_words_of_advice_or_a_note_does_not_make_a_message() {
        let visit = "⎿ You've hit your monthly spend limit · visit https://";
        let raise = "⎿ You've hit your monthly spend limit · raise it at https://";
        for (head, part) in [
            (visit, "a to raise it"),
            (raise, "a · your limit resets "),
            (raise, "a Your admin can enable extra usage at https://"),
        ] {
            assert_unrecognized(&[&wrapped(&format!(
                "{head}{}",
                part.repeat(600 / part.len())
            ))]);
        }
    }

    #[test]
    fn the_longest_advice_and_note_are_read_over_wrapped_rows() {
        let screen = "  ⎿  You've hit your channel's monthly spend limit · an org owner or
     channel manager can raise it in the channel's Claude settings Your
     admin can enable extra usage at
     https://claude.ai/admin-settings/usage.";
        let (block, end) = screen_blocks(ProviderKind::Claude, screen).next().unwrap();
        assert_eq!((block.cause, end), (BlockCause::Quota, 3));
    }
}
