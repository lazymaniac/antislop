use super::claude_quota;
use std::iter;

const MOST_WORDS_IN_A_CLOCK: usize = 2;
const CLAUDE_CAPACITY_SENTENCE: &str = "this may be a temporary capacity issue";
pub(super) const WINDOW_NAMES: [&str; 7] = [
    "", "5-hour ", "session ", "weekly ", "usage ", "Opus ", "Sonnet ",
];

struct Opening<'a> {
    words: &'a str,
    is_whole_shape: bool,
}

pub(super) fn matches_whole_shape(shape: &str, text: &str) -> bool {
    if let Some((part, rest)) = split_optional(shape) {
        return matches_whole_shape(&format!("{part}{rest}"), text)
            || matches_whole_shape(rest, text);
    }
    if let Some(hole) = shape.strip_prefix('{') {
        return hole
            .split_once('}')
            .is_some_and(|(kind, rest)| matches_from_hole(kind, rest, text));
    }
    let mut shape = shape.chars();
    let mut text = text.chars();
    match (shape.next(), text.next()) {
        (None, None) => true,
        (Some(expected), Some(found)) if expected == found => {
            matches_whole_shape(shape.as_str(), text.as_str())
        }
        _ => false,
    }
}

fn matches_from_hole(kind: &str, rest: &str, text: &str) -> bool {
    let shortest = if rest.is_empty() { text.len() } else { 0 };
    let longest = match kind {
        "name" => text.find(char::is_whitespace).unwrap_or(text.len()),
        _ => text.len(),
    };
    let openings = possible_openings(rest);
    (shortest..=longest)
        .filter(|end| text.is_char_boundary(*end) && might_match(&openings, &text[*end..]))
        .any(|end| hole_accepts(kind, &text[..end]) && matches_whole_shape(rest, &text[end..]))
}

fn split_optional(shape: &str) -> Option<(&str, &str)> {
    shape.strip_prefix('<')?.split_once('>')
}

fn possible_openings(shape: &str) -> Vec<Opening<'_>> {
    if let Some((part, rest)) = split_optional(shape) {
        let mut openings = possible_openings(rest);
        openings.push(Opening {
            words: leading_words(part),
            is_whole_shape: false,
        });
        return openings;
    }
    let words = leading_words(shape);
    vec![Opening {
        words,
        is_whole_shape: words == shape,
    }]
}

fn might_match(openings: &[Opening<'_>], text: &str) -> bool {
    openings.iter().any(|opening| {
        if opening.is_whole_shape {
            text == opening.words
        } else {
            text.starts_with(opening.words)
        }
    })
}

fn leading_words(shape: &str) -> &str {
    shape.split(['<', '{']).next().unwrap_or_default()
}

/// Whether `text` begins with what `shape` says before its first variable part.
pub(super) fn fixed_start_matches(shape: &str, text: &str) -> bool {
    text.starts_with(leading_words(shape))
}

pub(super) fn hole_accepts(kind: &str, value: &str) -> bool {
    let only = |allowed: fn(char) -> bool| !value.is_empty() && value.chars().all(allowed);
    match kind {
        "error_mark" => ["⎿", "∷"].contains(&value),
        "status_page" => names_status_page_or_gateway(value),
        "optional_window_name" => WINDOW_NAMES.contains(&value),
        "clock" => parse_leading_clock(value).is_some_and(|(_, _, rest)| rest.is_empty()),
        "possibly_dated_time" => clock_with_optional_date(value),
        "retry_advice" => is_retry_advice(value),
        "zone" => only(|c| c.is_ascii_alphanumeric() || "_/+-".contains(c)),
        "name" => only(|c| !c.is_whitespace() && !"'\"`".contains(c)),
        "code" => only(|c| c.is_ascii_alphanumeric() || c == '_'),
        "server_status" => is_server_status(value),
        "whole_number" => only(|c| c.is_ascii_digit()),
        "timeout_limit" => is_timeout_limit(value),
        "gemini_model" => value == "all Pro models" || hole_accepts("name", value),
        "num" => only(|c| c.is_ascii_digit() || c == '.'),
        "wait" => only(|c| c.is_ascii_digit() || " dhms".contains(c)),
        "spinner" => only(|c| ('\u{2800}'..='\u{28ff}').contains(&c) || "■⬝".contains(c)),
        "text" => !value.is_empty(),
        "server_text" => is_server_text(value),
        _ => claude_quota::accepts(kind, value),
    }
}

fn is_retry_advice(value: &str) -> bool {
    value == "try again later."
        || value
            .strip_prefix("try again at ")
            .and_then(|time| time.strip_suffix('.'))
            .is_some_and(clock_with_optional_date)
}

fn is_server_text(value: &str) -> bool {
    !value.is_empty() && !value.starts_with(CLAUDE_CAPACITY_SENTENCE)
}

fn is_server_status(value: &str) -> bool {
    value.len() == 3 && value.starts_with('5') && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_timeout_limit(value: &str) -> bool {
    let number = value
        .strip_prefix("the limit in force (")
        .and_then(|limit| limit.strip_suffix(" by default)"))
        .unwrap_or(value);
    hole_accepts("whole_number", number)
}

fn names_status_page_or_gateway(value: &str) -> bool {
    value == "https://status.claude.com"
        || value
            .strip_prefix("your inference gateway (")
            .and_then(|gateway| gateway.strip_suffix(')'))
            .is_some_and(|host| hole_accepts("name", host))
}

fn clock_with_optional_date(value: &str) -> bool {
    const NAMES: [&str; 20] = [
        "at", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun", "Jan", "Feb", "Mar", "Apr", "May",
        "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = |word: &str| {
        word.is_empty()
            || NAMES.contains(&word)
            || word.len() <= 4 && word.starts_with(|c: char| c.is_ascii_digit())
    };
    value
        .rmatch_indices(' ')
        .map(|(index, _)| index + 1)
        .chain(iter::once(0))
        .take(MOST_WORDS_IN_A_CLOCK)
        .any(|start| {
            parse_leading_clock(&value[start..]).is_some_and(|(_, _, rest)| rest.is_empty())
                && value[..start].split([' ', ',']).all(date)
        })
}

pub(super) fn parse_leading_clock(text: &str) -> Option<(i32, i32, &str)> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let length = digits(text);
    if !(1..=2).contains(&length) {
        return None;
    }
    let hour: i32 = text[..length].parse().ok()?;
    let mut rest = &text[length..];
    let mut minute = 0;
    if let Some(after) = rest.strip_prefix(':') {
        if digits(after) != 2 {
            return None;
        }
        minute = after[..2].parse().ok()?;
        rest = &after[2..];
    }
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    let half = match rest.get(..2)?.to_ascii_lowercase().as_str() {
        "am" => 0,
        "pm" => 12,
        _ => return None,
    };
    ((1..=12).contains(&hour) && minute < 60).then(|| (hour % 12 + half, minute, &rest[2..]))
}
