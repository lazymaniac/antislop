use super::tests::cause;
use super::*;

const SPACES_FROM_JOINING_THREE_ROWS: usize = 2;

fn message_of_length(head: &str, tail: &str, length: usize) -> String {
    let filler = "x".repeat(length - head.chars().count() - tail.chars().count());
    format!("{head}{filler}{tail}")
}

#[test]
fn a_claude_message_is_matched_up_to_the_limit() {
    let message =
        |length| message_of_length("⎿ You've hit your limit · resets 2:30am (", ")", length);
    assert_eq!(
        cause(ProviderKind::Claude, &message(MESSAGE_LIMIT)),
        Some(BlockCause::Quota)
    );
    assert_eq!(
        cause(ProviderKind::Claude, &message(MESSAGE_LIMIT + 1)),
        None
    );
}

#[test]
fn a_wrapped_codex_message_is_measured_joined_and_no_row_of_it_is_matched_alone() {
    let head = "■ unexpected status 503 Service Unavailable:";
    let last_row = ", request id: abc";
    let screen = |length| {
        let room = length - head.chars().count() - last_row.len() - SPACES_FROM_JOINING_THREE_ROWS;
        let body = message_of_length("", ", url: http://127.0.0.1/v1", room);
        format!("{head}\n{body}\n{last_row}")
    };
    assert_eq!(
        cause(ProviderKind::Codex, &screen(MESSAGE_LIMIT)),
        Some(BlockCause::Unavailable)
    );
    assert_eq!(cause(ProviderKind::Codex, &screen(MESSAGE_LIMIT + 1)), None);
}

#[test]
fn a_pi_error_is_matched_up_to_the_limit() {
    let error = |length| message_of_length("No API key for provider: ", "", length);
    assert_eq!(
        cause(ProviderKind::Pi, &error(MESSAGE_LIMIT)),
        Some(BlockCause::Login)
    );
    assert_eq!(cause(ProviderKind::Pi, &error(MESSAGE_LIMIT + 1)), None);
}

#[test]
fn a_pi_error_in_an_http_body_is_measured_by_the_message_inside() {
    let error = |length| {
        let message = message_of_length("No API key for provider: ", "", length);
        format!(r#"401: {{"message":"{message}","type":"invalid_request_error"}}"#)
    };
    assert_eq!(
        cause(ProviderKind::Pi, &error(MESSAGE_LIMIT)),
        Some(BlockCause::Login)
    );
    assert_eq!(cause(ProviderKind::Pi, &error(MESSAGE_LIMIT + 1)), None);
}

#[test]
fn spacing_that_is_ignored_does_not_count_toward_the_limit() {
    let error = message_of_length("No API key for provider: ", "", MESSAGE_LIMIT);
    let spaced = format!("  {}  ", error.replace("key for", "key    for"));
    assert_eq!(cause(ProviderKind::Pi, &spaced), Some(BlockCause::Login));
}
