//! The variable parts of Claude's spend-limit and credit-balance messages.

use super::matcher::{WINDOW_NAMES, fixed_start_matches, hole_accepts, matches_whole_shape};

/// How to get the limit raised, as the errors page words it.
const ADVICE: [&str; 5] = [
    " · raise it at {usage_page}",
    " · ask your admin for a higher limit",
    " · visit {usage_page} to raise it",
    " · ask your admin to raise it at {usage_page}",
    " · an org owner or channel manager can raise it in the channel's Claude settings",
];

/// The row the CLI draws below a limit message. After a spend limit's advice a
/// reset can stand there instead.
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
        "limit_note" => is_limit_note(value),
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

fn is_limit_note(text: &str) -> bool {
    NOTES.iter().any(|note| matches_whole_shape(note, text))
}

/// Only the words before a note's usage page are compared, because a stored
/// message has the page's address redacted.
pub(super) fn begins_with_limit_note(text: &str) -> bool {
    NOTES.iter().any(|note| fixed_start_matches(note, text))
}

fn is_note(text: &str) -> bool {
    is_limit_note(text)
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
    use super::super::reset::reset_in_zone;
    use super::super::tests::{ZONE, assert_unrecognized, january_2026_local_ms};
    use super::super::{BlockCause, ProviderBlock, screen_blocks};
    use super::NOTES;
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

    const LIMITS: [&str; 3] = ["weekly limit", "5-hour limit", "limit"];

    fn notes() -> impl Iterator<Item = String> {
        let page = "https://claude.ai/admin-settings/usage";
        NOTES
            .iter()
            .map(move |note| note.trim_start().replace("{usage_page}", page))
    }

    #[track_caller]
    fn assert_quota_ends_on_row(screen: &str, row: usize) -> ProviderBlock {
        let (block, end) = screen_blocks(ProviderKind::Claude, screen).next().unwrap();
        assert_eq!((block.cause, end), (BlockCause::Quota, row), "{screen}");
        block
    }

    #[test]
    fn a_note_below_a_limit_message_is_part_of_it_and_keeps_the_reset() {
        let at = january_2026_local_ms(15, 2, 30);
        for limit in LIMITS {
            for zone in ["", " (Europe/Warsaw)"] {
                for note in notes() {
                    let message = format!("  ⎿  You've hit your {limit} · resets 2:30am{zone}");
                    let screen = format!("{message}\n     {note}");
                    let block = assert_quota_ends_on_row(&screen, 1);
                    let reset = reset_in_zone(&block.reason, at - 3_600_000, ZONE);
                    assert_eq!(reset, Some(at), "{screen}");
                }
            }
            for note in notes() {
                assert_quota_ends_on_row(&format!("  ⎿  You've hit your {limit}\n     {note}"), 1);
            }
        }
    }

    #[test]
    fn a_note_does_not_lift_the_five_hour_bound() {
        let just_passed = january_2026_local_ms(15, 2, 31);
        for note in notes() {
            let screen = format!("⎿  You've hit your 5-hour limit · resets 2:30am\n     {note}");
            let block = assert_quota_ends_on_row(&screen, 1);
            assert_eq!(reset_in_zone(&block.reason, just_passed, ZONE), None);
        }
    }

    #[test]
    fn only_one_exact_note_in_the_row_directly_below_joins_a_limit_message() {
        let message = "  ⎿  You've hit your weekly limit · resets 2:30am";
        let note = "/upgrade to increase your usage limit.";
        for below in [
            "     /upgrade to a bigger plan.".to_owned(),
            format!("     {note} Then retry."),
            format!("\n     {note}"),
            note.to_owned(),
        ] {
            let block = assert_quota_ends_on_row(&format!("{message}\n{below}"), 0);
            assert_eq!(block.reason, message.trim_start());
        }
        for second in [note, "Retrying the request."] {
            let screen = format!("{message}\n     {note}\n     {second}");
            let block = assert_quota_ends_on_row(&screen, 1);
            assert!(block.reason.ends_with(note), "{}", block.reason);
        }
    }

    #[test]
    fn an_unmarked_or_quoted_limit_message_with_a_note_is_not_a_block() {
        for limit in LIMITS {
            for note in notes() {
                let message = format!("You've hit your {limit} · resets 2:30am");
                assert_unrecognized(&[
                    &format!("{message}\n     {note}"),
                    &format!("⏺ {message}\n     {note}"),
                    &format!("> ⎿  {message}\n     {note}"),
                    &format!("  ⎿  \"{message}\n     {note}\""),
                    &format!("  ⎿  `{message} {note}`"),
                ]);
            }
        }
    }

    #[test]
    fn repeating_the_words_of_a_note_after_a_limit_does_not_make_a_message() {
        let head = "⎿ You've hit your weekly limit · resets 2:30am";
        for part in [
            " /upgrade to increase your usage limit.",
            " a Your admin can enable extra usage at https://",
            " 2:30am (a) /usage-credits to",
        ] {
            let repeated = part.repeat(600 / part.len());
            assert_unrecognized(&[&wrapped(&format!("{head}{repeated}"))]);
        }
    }
}
