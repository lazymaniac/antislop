//! A CLI's own error that no rule recognises.

use super::{message_rows, rejected_request, screen_blocks};
use crate::config::ProviderKind;

pub(in crate::lean::native) struct UnrecognisedError {
    /// The row it starts on, as shown.
    pub(in crate::lean::native) first_row: String,
    /// The error with its wrapped rows joined.
    pub(in crate::lean::native) message: String,
}

/// The error that ends `rows`, when the CLI marks it as its own and no rule
/// recognises it.
pub(in crate::lean::native) fn unrecognised_error(
    provider: ProviderKind,
    rows: &str,
) -> Option<UnrecognisedError> {
    let is_marked = error_mark(provider)?;
    let rows: Vec<&str> = rows.lines().collect();
    let start = rows.iter().rposition(|row| is_marked(row))?;
    let parts: Vec<String> = message_rows(provider, &rows[start..]).collect();
    let ends_the_output = start + parts.len() == rows.len();
    (ends_the_output && !is_recognised(provider, &rows[start..])).then(|| UnrecognisedError {
        first_row: rows[start].to_owned(),
        message: parts.join(" "),
    })
}

/// Whether a rule recognises the whole message, not only a beginning of it.
fn is_recognised(provider: ProviderKind, rows: &[&str]) -> bool {
    let message = rows.join("\n");
    screen_blocks(provider, &message)
        .chain(rejected_request(provider, &message))
        .any(|(_, end)| end + 1 == rows.len())
}

/// How `provider`'s CLI marks a row as an error of its own. Without such a mark
/// none of its errors is unrecognised.
pub(in crate::lean::native) fn error_mark(provider: ProviderKind) -> Option<fn(&str) -> bool> {
    match provider {
        ProviderKind::Claude => Some(|row| after_claude_mark(row).is_some_and(names_api_error)),
        ProviderKind::Codex => {
            Some(|row| row.starts_with("■ ") && !row.starts_with("■ Conversation interrupted"))
        }
        _ => None,
    }
}

/// A notice starts at the left edge and a tool output row at most two columns
/// in. Text indented further, or a `∷` that is indented, is part of a message.
fn after_claude_mark(row: &str) -> Option<&str> {
    let tool_output = || {
        let text = row.trim_start();
        (row.len() - text.len() <= 2)
            .then(|| text.strip_prefix('⎿'))
            .flatten()
    };
    row.strip_prefix('∷')
        .or_else(tool_output)
        .map(str::trim_start)
}

fn names_api_error(text: &str) -> bool {
    let text = text.strip_prefix("Please run /login · ").unwrap_or(text);
    text.strip_prefix("API Error")
        .is_some_and(|rest| rest.starts_with(':') || rest.starts_with(" ("))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(provider: ProviderKind, rows: &str) -> Option<String> {
        unrecognised_error(provider, rows).map(|error| error.message)
    }

    #[test]
    fn a_marked_error_at_the_end_is_joined_with_its_wrapped_rows() {
        let long = format!("∷ API Error: 400 bad{}", "\n  row".repeat(20));
        for (rows, expected) in [
            ("∷ API Error: 400 bad", "∷ API Error: 400 bad"),
            ("  ⎿  API Error (400) bad", "⎿  API Error (400) bad"),
            (
                "⏺ Done.\n∷ Please run /login · API Error: 403\n  denied",
                "∷ Please run /login · API Error: 403 denied",
            ),
        ] {
            assert_eq!(
                message(ProviderKind::Claude, rows).as_deref(),
                Some(expected)
            );
        }
        assert!(
            message(ProviderKind::Claude, &long)
                .unwrap()
                .ends_with("row row")
        );
        assert_eq!(
            message(ProviderKind::Codex, "■ stream error: bad\nrequest").as_deref(),
            Some("■ stream error: bad request")
        );
    }

    #[test]
    fn other_rows_are_not_the_clis_own_error() {
        for rows in [
            "⏺ API Error: 400 bad",
            "● The log said ∷ API Error: 400 bad",
            "⏺ The CLI printed\n  ∷ API Error: 400 bad",
            "⏺ Bash(cat log)\n  ⎿  one\n     ⎿  API Error: 400 bad",
            "  ⎿  Error: API Error: 400 bad",
            "  ⎿  API Errors: 3",
            "∷ Auto-update failed",
            "⚠ API Error: 400 bad",
            "API Error: 400 bad",
            "∷ API Error: 400 bad\n⏺ Connected again.",
            "∷ API Error: 400 bad\n\n  Connected again.",
            "∷ API Error: Unable to connect to API (EPIPE)",
            "■ stream error",
        ] {
            assert_eq!(message(ProviderKind::Claude, rows), None, "{rows}");
        }
        for rows in [
            "■ Conversation interrupted - tell the model what to do differently.",
            "• ■ stream error",
            "  ■ stream error",
            "■ stream error\n• Ran cargo test",
            "■ Selected model is at capacity. Please try a different model.",
            "∷ API Error: 400 bad",
        ] {
            assert_eq!(message(ProviderKind::Codex, rows), None, "{rows}");
        }
    }

    #[test]
    fn providers_without_an_error_mark_have_no_unrecognised_error() {
        for provider in [
            ProviderKind::Agy,
            ProviderKind::Gemini,
            ProviderKind::Opencode,
            ProviderKind::Pi,
        ] {
            for rows in ["∷ API Error: 400 bad", "■ stream error"] {
                assert_eq!(message(provider, rows), None, "{rows}");
            }
        }
    }
}
