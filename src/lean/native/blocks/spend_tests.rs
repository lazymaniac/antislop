//! Claude's spend limits and empty credit balance.

use super::tests::{ZONE, assert_unrecognized, cause, january_2026_local_ms};
use super::*;

const LIMITS: [&str; 9] = [
    "monthly spend limit",
    "individual spend limit",
    "org's monthly spend limit",
    "team's shared budget",
    "channel's monthly spend limit",
    "monthly usage limit",
    "individual usage limit",
    "org's monthly usage limit",
    "channel's monthly usage limit",
];

const ADVICE: [&str; 7] = [
    "",
    " · raise it at https://claude.ai/settings/usage?from=cc_cli_limit_message",
    " · raise it at clau.de/usage-credits",
    " · ask your admin for a higher limit",
    " · visit https://claude.ai/admin-settings/usage to raise it",
    " · ask your admin to raise it at https://claude.ai/admin-settings/usage",
    " · an org owner or channel manager can raise it in the channel's Claude settings",
];

const NOTES: [&str; 8] = [
    "",
    " · your session limit resets 3:45pm",
    " · your weekly limit resets Mon 12:00am",
    " Your 5-hour limit resets 12:32am (Europe/Warsaw)",
    " /upgrade to increase your usage limit.",
    " /usage-credits to adjust your monthly spend limit.",
    " /usage-credits to request more usage from your admin.",
    " Your admin can enable extra usage at https://claude.ai/admin-settings/usage.",
];

const CREDIT: [&str; 3] = [
    "Credit balance is too low",
    "Credit balance too low · Add funds: https://platform.claude.com/settings/billing",
    "Credit balance too low · Add funds: https://platform.claude.com/spending/billing",
];

fn assert_quota_with_either_mark(message: &str) {
    for mark in ["⎿  ", "∷ "] {
        let marked = format!("{mark}{message}");
        assert_eq!(
            cause(ProviderKind::Claude, &marked),
            Some(BlockCause::Quota),
            "{marked}"
        );
    }
}

fn assert_only_the_marked_message_counts(message: &str) {
    assert_unrecognized(&[
        message,
        &format!("⏺ {message}"),
        &format!("● {message}"),
        &format!("> ∷ {message}"),
        &format!("∷ \"{message}\""),
        &format!("∷ `{message}`"),
        &format!("∷ The log said {message}"),
        &format!("∷ {message} That is what the old client printed."),
        &format!("  ⎿  {message}, as the log said"),
    ]);
}

#[test]
fn every_spend_limit_is_quota_with_either_mark() {
    for limit in LIMITS {
        for advice in ADVICE {
            assert_quota_with_either_mark(&format!("You've hit your {limit}{advice}"));
        }
    }
    for note in NOTES {
        assert_quota_with_either_mark(&format!("You've hit your monthly spend limit{note}"));
        assert_quota_with_either_mark(&format!("You've hit your {}{}{note}", LIMITS[1], ADVICE[3]));
    }
}

#[test]
fn an_empty_credit_balance_is_quota_with_either_mark() {
    CREDIT.into_iter().for_each(assert_quota_with_either_mark);
}

#[test]
fn an_unmarked_quoted_or_continued_spend_or_credit_message_is_not_a_block() {
    for limit in LIMITS {
        assert_only_the_marked_message_counts(&format!("You've hit your {limit}"));
    }
    for advice in ADVICE {
        assert_only_the_marked_message_counts(&format!(
            "You've hit your monthly spend limit{advice}"
        ));
    }
    for note in NOTES {
        assert_only_the_marked_message_counts(&format!(
            "You've hit your monthly spend limit{note}"
        ));
    }
    CREDIT
        .into_iter()
        .for_each(assert_only_the_marked_message_counts);
}

#[test]
fn only_the_documented_limits_advice_and_pages_match() {
    assert_unrecognized(&[
        "  ⎿  You've hit your daily spend limit",
        "  ⎿  You've hit your team's spend limit",
        "  ⎿  You've hit your shared budget",
        "  ⎿  You've hit your monthly spend limit · try tomorrow",
        "  ⎿  You've hit your monthly spend limit · raise it at once",
        "  ⎿  You've hit your monthly spend limit · raise it at https://claude.ai/settings/usage today",
        "  ⎿  You've hit your monthly spend limit · your session limit resets soon",
        "  ⎿  You've hit your monthly spend limit /upgrade to a bigger plan.",
        "  ⎿  Credit balance is too low to run the migration",
        "  ⎿  Credit balance too low · Add funds: https://example.com/billing",
        "  ⎿  spend limit reached · resets Dec 1",
        "  ⎿  spend limit unavailable",
        "  ⎿  This request exceeds your group's budget. Ask your organization's admins to raise it, or try again after it resets on November 1 at 00:00 UTC.",
        "∷ API Error: Usage credits required for 1M context · run /usage-credits to turn them on (they take effect after you restart Claude Code), or /model to switch to standard context",
        "  ⎿  You're out of usage credits",
        "  ⎿  Could not update your spend limit: too low",
    ]);
}

fn reset_of(message: &str, now_ms: i64) -> Option<i64> {
    classify_screen(ProviderKind::Claude, message)
        .unwrap()
        .with_reset_as_of(now_ms)
        .resets_at_ms
}

#[test]
fn the_session_reset_in_a_spend_limit_message_is_the_block_reset() {
    let now = january_2026_local_ms(15, 13, 0);
    let at = Some(january_2026_local_ms(15, 15, 45));
    let message = "⎿  You've hit your monthly spend limit · your session limit resets 3:45pm";
    assert_eq!(reset_of(message, now), at);
    for advice in ADVICE {
        let message = format!(
            "∷ You've hit your org's monthly spend limit{advice} · your session limit resets 3:45pm"
        );
        assert_eq!(reset_of(&message, now), at, "{message}");
    }
    let wrapped = "  ⎿  You've hit your monthly spend limit · raise it at clau.de/usage-credits\n     Your 5-hour limit resets 3:45pm (Europe/Warsaw)";
    assert_eq!(reset_in_zone(wrapped, now, ZONE), at);
}

#[test]
fn a_spend_or_credit_message_without_a_clock_time_gives_no_reset() {
    let now = january_2026_local_ms(15, 13, 0);
    let weekly = " · your weekly limit resets Mon 12:00am";
    for advice in ADVICE.into_iter().chain([weekly]) {
        let message = format!("⎿  You've hit your monthly spend limit{advice}");
        assert_eq!(reset_of(&message, now), None, "{message}");
    }
    for message in CREDIT {
        assert_eq!(reset_of(&format!("⎿  {message}"), now), None, "{message}");
    }
}

/// The message the CLI's last row ends, so that a running turn ends on it.
fn assert_ends_on_the_last_row(screen: &str, last_row: &str) {
    let above_the_box = screen.split("\n────").next().unwrap().trim_end();
    assert!(above_the_box.ends_with(last_row), "{above_the_box}");
    let (block, end) = screen_blocks(ProviderKind::Claude, above_the_box)
        .next()
        .unwrap();
    assert_eq!(block.cause, BlockCause::Quota);
    assert_eq!(end + 1, above_the_box.lines().count(), "{above_the_box}");
}

#[test]
fn the_row_below_a_recorded_spend_limit_belongs_to_the_message() {
    assert_ends_on_the_last_row(
        include_str!(
            "../../../../tests/fixtures/provider_blocks/claude/quota-real-spend-limit-screen.txt"
        ),
        "/upgrade to increase your usage limit.",
    );
    assert_ends_on_the_last_row(
        include_str!(
            "../../../../tests/fixtures/provider_blocks/claude/quota-real-org-spend-limit-screen.txt"
        ),
        "at https://claude.ai/admin-settings/usage.",
    );
}
