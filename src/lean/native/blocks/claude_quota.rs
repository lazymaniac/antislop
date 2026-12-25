//! The variable parts of Claude's spend-limit and credit-balance messages.

use super::matcher::matches_whole_shape;

/// How to get the limit raised, as the errors page words it.
const ADVICE: [&str; 5] = [
    " · raise it at {usage_page}",
    " · ask your admin for a higher limit",
    " · visit {usage_page} to raise it",
    " · ask your admin to raise it at {usage_page}",
    " · an org owner or channel manager can raise it in the channel's Claude settings",
];

/// What can follow the advice: the reset of the plan window that ran out, as the
/// errors page words it, or the row the CLI draws below the message.
const NOTES: [&str; 6] = [
    " · your {optional_window_name}limit resets {possibly_dated_time}< ({zone})>",
    " Your {optional_window_name}limit resets {possibly_dated_time}< ({zone})>",
    " /upgrade to increase your usage limit.",
    " /usage-credits to adjust your monthly spend limit.",
    " /usage-credits to request more usage from your admin.",
    " Your admin can enable extra usage at {usage_page}.",
];

const BILLING_PAGES: [&str; 2] = [
    "https://platform.claude.com/settings/billing",
    "https://platform.claude.com/spending/billing",
];

pub(super) fn accepts(kind: &str, value: &str) -> bool {
    let any_of = |shapes: &[&str]| shapes.iter().any(|shape| matches_whole_shape(shape, value));
    match kind {
        "spend_limit" => names_spend_limit(value),
        "spend_advice" => any_of(&ADVICE),
        "spend_note" => any_of(&NOTES),
        "usage_page" => names_usage_page(value),
        "billing_page" => BILLING_PAGES.contains(&value),
        _ => false,
    }
}

/// Usage-based billing says `usage limit` where other plans say `spend limit`.
fn names_spend_limit(value: &str) -> bool {
    let owners = [
        "monthly",
        "individual",
        "org's monthly",
        "channel's monthly",
    ];
    value == "team's shared budget"
        || owners.iter().any(|owner| {
            value
                .strip_prefix(owner)
                .is_some_and(|limit| [" spend limit", " usage limit"].contains(&limit))
        })
}

fn names_usage_page(value: &str) -> bool {
    value == "clau.de/usage-credits"
        || value
            .strip_prefix("https://")
            .is_some_and(|address| matches_whole_shape("{name}", address))
}
