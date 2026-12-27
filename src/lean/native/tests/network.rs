//! The final messages Agy, Gemini and OpenCode print once they stop retrying a
//! connection that fails.

use super::*;
use blocks::{BlockCause::Unavailable, classify_screen};

const GEMINI_FAILED: &str = "✕ [API Error: exception TypeError: fetch failed sending request]";
const OPENCODE_FAILED: &str = "  ┃  Cannot connect to API: Unable to connect. Is the computer able to access the url?\n     ▣  Build · Fake model";
const AGY_FAILED: &str = "⚠ There was a network issue connecting to the server, please try again.\nError ID: 00000000-0000-0000-0000-000000000000-9";

/// Each CLI with its recorded failure, the start of its message and the rows of
/// its input box and footer.
const FAILED: [(&str, ProviderKind, &str, &str, usize); 4] = [
    (
        "gemini",
        ProviderKind::Gemini,
        captured!("gemini/unavailable-real-fetch-failed"),
        "✕ [API Error:",
        6,
    ),
    (
        "opencode-connect",
        ProviderKind::Opencode,
        captured!("opencode/unavailable-real-connect"),
        "┃  Cannot connect to API: Unable",
        6,
    ),
    (
        "opencode-socket",
        ProviderKind::Opencode,
        captured!("opencode/unavailable-real-socket"),
        "┃  Cannot connect to API: The socket",
        6,
    ),
    (
        "agy",
        ProviderKind::Agy,
        captured!("agy/unavailable-real-network"),
        "⚠ There was a network issue",
        4,
    ),
];

#[test]
fn recorded_network_failures_above_the_input_box_are_blocks() {
    let cases = FAILED
        .map(|(name, provider, screen, reason, _)| (name, provider, screen, Unavailable, reason));
    assert_blocks(&cases);
}

/// `screen` with `text` above its last `rows` lines.
fn above_the_box(screen: &str, rows: usize, text: &str) -> String {
    let lines: Vec<&str> = screen.trim_end().lines().collect();
    let (output, input_box) = lines.split_at(lines.len() - rows);
    format!("{}\n{text}\n{}", output.join("\n"), input_box.join("\n"))
}

#[test]
fn a_retrying_network_screen_is_not_a_block() {
    let (agy, gemini) = (ProviderKind::Agy, ProviderKind::Gemini);
    let opencode = ProviderKind::Opencode;
    let agy_screen = captured!("agy/none-real-retrying");
    let gemini_screen = captured!("gemini/none-real-retrying");
    let opencode_screen = captured!("opencode/none-real-retrying");
    // Even with the final message printed above the box and its status row.
    let agy_shown = above_the_box(agy_screen, 4, AGY_FAILED);
    let gemini_shown = above_the_box(gemini_screen, 5, GEMINI_FAILED);
    let opencode_shown = above_the_box(opencode_screen, 7, OPENCODE_FAILED);
    assert_no_blocks(&[
        ("agy", Shown::new(agy, agy_screen)),
        ("gemini", Shown::new(gemini, gemini_screen)),
        ("opencode", Shown::new(opencode, opencode_screen)),
        ("agy-message", Shown::new(agy, &agy_shown)),
        ("gemini-message", Shown::new(gemini, &gemini_shown)),
        ("opencode-message", Shown::new(opencode, &opencode_shown)),
    ]);
}

#[test]
fn a_network_failure_the_agent_went_on_from_is_not_a_block() {
    let screens = FAILED.map(|(name, provider, screen, _, rows)| {
        let answer = "  The request went through.";
        (name, provider, above_the_box(screen, rows, answer))
    });
    let cases = screens
        .each_ref()
        .map(|(name, provider, screen)| (*name, Shown::new(*provider, screen)));
    assert_no_blocks(&cases);
}

#[test]
fn agent_text_about_a_network_failure_is_not_a_block() {
    let quoted = [
        (ProviderKind::Gemini, "TypeError: fetch failed"),
        (
            ProviderKind::Gemini,
            "[API Error: exception TypeError: fetch failed sending request]",
        ),
        (
            ProviderKind::Gemini,
            "✦ The log ends with ✕ [API Error: exception TypeError: fetch failed sending request]",
        ),
        (
            ProviderKind::Opencode,
            "     Cannot connect to API: Unable to connect. Is the computer able to access the url?",
        ),
        (
            ProviderKind::Opencode,
            "  ┃  why do I see Cannot connect to API: Unable to connect. Is the computer able to access the url?",
        ),
        (
            ProviderKind::Agy,
            "There was a network issue connecting to the server, please try again.\nError ID: 1",
        ),
        (
            ProviderKind::Agy,
            "⚠ There was a network issue connecting to the server, please try again.",
        ),
    ];
    for (provider, text) in quoted {
        assert_eq!(classify_screen(provider, text), None, "{text}");
    }
}
