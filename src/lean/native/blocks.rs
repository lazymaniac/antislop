use crate::config::ProviderKind;
use crate::lean::agent::persisted_error;
use crate::lean::local_time::local_calendar;
use std::{env, fs, iter};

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
        self.resets_at_ms = reset_at_ms(&self.reason, now_ms);
        self
    }
}

struct Rule(BlockCause, &'static [&'static str]);

use BlockCause::{Login, Quota, Unavailable};

const CLAUDE: &[Rule] = &[
    Rule(
        Quota,
        &[
            "⎿ You've hit your {optional_window_name}limit< · resets {possibly_dated_time}>< ({zone})>",
        ],
    ),
    Rule(
        Quota,
        &["∷ Usage limit reached< again> · set to continue automatically at {clock}"],
    ),
    Rule(
        Quota,
        &["⚠ Usage limit reached · limit resets {clock}< · /upgrade for higher limits>"],
    ),
    Rule(Login, &["⎿ Not logged in · Please run /login"]),
    Rule(Login, &["⎿ Login expired · Please run /login"]),
    Rule(Login, &["⎿ OAuth token revoked · Please run /login"]),
    Rule(Login, &["⎿ Invalid API key · Fix external API key"]),
    Rule(
        Login,
        &[
            "Select login method:",
            "<❯ >1. Claude account with subscription<{text}>",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: Repeated 529 Overloaded errors. The API is at capacity — this is usually temporary. Try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "{error_mark} API Error: 500 Internal server error. This is a server-side issue, usually temporary — try again in a moment. If it persists, check {status_page}.",
        ],
    ),
    Rule(
        Unavailable,
        &["{error_mark} API Error: Server is temporarily limiting requests (not your usage limit)"],
    ),
];

const CODEX: &[Rule] = &[
    Rule(
        Quota,
        &["■ You've hit your usage limit.< Try again at {possibly_dated_time}.>"],
    ),
    Rule(Quota, &["■ You've hit your usage limit. Try again later."]),
    Rule(
        Quota,
        &[
            "■ You've hit your usage limit for {name}. Switch to another model now, or {retry_advice}",
        ],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. Upgrade to {text} {retry_advice}"],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. Visit {text} {retry_advice}"],
    ),
    Rule(
        Quota,
        &["■ You've hit your usage limit. To get more access now, {text} {retry_advice}"],
    ),
    Rule(
        Login,
        &["■ Your access token could not be refreshed. Please log out and sign in again."],
    ),
    Rule(
        Login,
        &[
            "■ Your access token could not be refreshed because you have since logged out or signed in to another account. Please sign in again.",
        ],
    ),
    Rule(
        Login,
        &[
            "Sign in with ChatGPT to use Codex as part of your paid plan",
            "or connect an API key for usage-based billing",
        ],
    ),
    Rule(
        Unavailable,
        &["■ Selected model is at capacity. Please try a different model."],
    ),
    Rule(
        Unavailable,
        &["■ exceeded retry limit, last status: 429 Too Many Requests<, request id: {name}>"],
    ),
    Rule(
        Unavailable,
        &["■ exceeded retry limit, last status: 503 Service Unavailable<, request id: {name}>"],
    ),
    Rule(
        Unavailable,
        &[
            "■ unexpected status 503 Service Unavailable: {text}, url: {name}<, cf-ray: {name}><, request id: {name}>",
        ],
    ),
    Rule(
        Unavailable,
        &["■ We're currently experiencing high demand, which may cause temporary errors."],
    ),
];

const AGY: &[Rule] = &[
    Rule(
        Quota,
        &["You've reached your quota limit.< Resets {possibly_dated_time}.>"],
    ),
    Rule(
        Login,
        &["Welcome to the Antigravity CLI. You are currently not signed in."],
    ),
    Rule(Login, &["Welcome back! You are currently not signed in."]),
    Rule(
        Unavailable,
        &["Our servers are experiencing high traffic right now, please try again in a minute."],
    ),
];

const GEMINI: &[Rule] = &[
    Rule(
        Quota,
        &[
            "Usage limit reached for {gemini_model}.",
            "/model to switch models.",
        ],
    ),
    Rule(
        Login,
        &[
            "Terms of Services and Privacy Notice for Gemini CLI",
            "(Use Enter to select)",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "We are currently experiencing high demand< for {gemini_model}>.",
            "/model to switch models.",
        ],
    ),
];

const OPENCODE: &[Rule] = &[
    Rule(
        Quota,
        &[
            "<{spinner} >Free usage exceeded, subscribe to Go [retrying <in {wait} >attempt #{num}]< esc interrupt>",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "<{spinner} >Provider is overloaded [retrying <in {wait} >attempt #{num}]< esc interrupt>",
        ],
    ),
];

const PI: &[Rule] = &[
    Rule(
        Quota,
        &["You have hit your ChatGPT usage limit< ({name} plan)>.< Try again in ~{num} min.>"],
    ),
    Rule(Login, &["No API key for provider: {name}"]),
    Rule(
        Unavailable,
        &["Connection error.: connect ECONNREFUSED {name}"],
    ),
    Rule(
        Unavailable,
        &["terminated: other side closed (UND_ERR_SOCKET)"],
    ),
    Rule(
        Unavailable,
        &[
            "Model '{name}' is busy; cannot start work while unload is pending until active requests finish or are aborted",
        ],
    ),
    Rule(
        Unavailable,
        &["Request aborted because model '{name}' is being unloaded"],
    ),
];

const PI_LOCAL_MEMORY: &[Rule] = &[
    Rule(
        Unavailable,
        &[
            "[METAL] Command buffer execution failed: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory).",
        ],
    ),
    Rule(
        Unavailable,
        &[
            "oMLX prefill memory guard rejected this prompt: Prefill would require ~{num} GB peak {text}",
        ],
    ),
    Rule(
        Unavailable,
        &["oMLX memory guard: Request aborted mid-prefill: process memory limit exceeded {text}"],
    ),
];

#[cfg(test)]
pub(crate) fn classify_screen(provider: ProviderKind, fresh_lines: &str) -> Option<ProviderBlock> {
    screen_blocks(provider, fresh_lines)
        .next()
        .map(|(block, _)| block)
}

/// Every rule the lines match, in table order, each with the index of the line
/// its last message ends on.
pub(super) fn screen_blocks(
    provider: ProviderKind,
    fresh_lines: &str,
) -> impl Iterator<Item = (ProviderBlock, usize)> {
    let rules = match provider {
        ProviderKind::Claude => CLAUDE,
        ProviderKind::Codex => CODEX,
        ProviderKind::Agy => AGY,
        ProviderKind::Gemini => GEMINI,
        ProviderKind::Opencode => OPENCODE,
        ProviderKind::Pi => &[],
    };
    let lines: Vec<&str> = fresh_lines.lines().collect();
    let messages: Vec<Vec<String>> = (0..lines.len())
        .map(|index| wrapped_readings_longest_first(provider, &lines[index..]))
        .collect();
    rules.iter().filter_map(move |Rule(cause, shapes)| {
        let find_newest = |shape: &str| {
            messages
                .iter()
                .enumerate()
                .rev()
                .find_map(|(start, readings)| {
                    let shorter = readings.iter().position(|message| {
                        matches_whole_shape(shape, &collapse_spacing_and_apostrophes(message))
                    })?;
                    Some((&readings[shorter], start + readings.len() - 1 - shorter))
                })
        };
        let (first, others) = shapes.split_first()?;
        let (message, mut end) = find_newest(first)?;
        for shape in others {
            end = end.max(find_newest(shape)?.1);
        }
        Some((ProviderBlock::new(*cause, message), end))
    })
}

pub(crate) fn classify_pi(error: &str) -> Option<ProviderBlock> {
    let unwrapped = message_inside_http_error(error);
    let message = collapse_spacing_and_apostrophes(unwrapped.as_deref().unwrap_or(error));
    PI.iter()
        .chain(PI_LOCAL_MEMORY)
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

fn wrapped_readings_longest_first(provider: ProviderKind, lines: &[&str]) -> Vec<String> {
    let text = |line: &str| {
        let line = line.trim();
        if provider == ProviderKind::Gemini {
            line.trim_matches('│').trim().to_owned()
        } else {
            line.to_owned()
        }
    };
    let Some(first) = lines.first() else {
        return Vec::new();
    };
    let mut readings = vec![text(first)];
    if readings[0].starts_with(['⎿', '■', '∷']) {
        let unindented = provider == ProviderKind::Codex;
        for line in lines.iter().skip(1).take(5) {
            let next = text(line);
            if !(unindented || line.starts_with(char::is_whitespace)) || ends_wrapped_message(&next)
            {
                break;
            }
            readings.push(format!("{} {next}", readings[readings.len() - 1]));
        }
    }
    readings.reverse();
    readings
}

fn ends_wrapped_message(line: &str) -> bool {
    line.is_empty()
        || line.starts_with([
            '⎿', '■', '⏺', '∷', '⚠', '•', '◦', '└', '─', '❯', '›', '✻', '>',
        ])
}

fn collapse_spacing_and_apostrophes(message: &str) -> String {
    message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('’', "'")
}

fn matches_whole_shape(shape: &str, text: &str) -> bool {
    if let Some(optional) = shape.strip_prefix('<') {
        return optional.split_once('>').is_some_and(|(part, rest)| {
            matches_whole_shape(&format!("{part}{rest}"), text) || matches_whole_shape(rest, text)
        });
    }
    if let Some(hole) = shape.strip_prefix('{') {
        return hole.split_once('}').is_some_and(|(kind, rest)| {
            (0..=text.len())
                .filter(|end| text.is_char_boundary(*end))
                .any(|end| {
                    hole_accepts(kind, &text[..end]) && matches_whole_shape(rest, &text[end..])
                })
        });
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

fn hole_accepts(kind: &str, value: &str) -> bool {
    let only = |allowed: fn(char) -> bool| !value.is_empty() && value.chars().all(allowed);
    match kind {
        "error_mark" => ["⎿", "∷"].contains(&value),
        "status_page" => names_status_page_or_gateway(value),
        "optional_window_name" => [
            "", "5-hour ", "session ", "weekly ", "usage ", "Opus ", "Sonnet ",
        ]
        .contains(&value),
        "clock" => parse_leading_clock(value).is_some_and(|(_, _, rest)| rest.is_empty()),
        "possibly_dated_time" => clock_with_optional_date(value),
        "retry_advice" => {
            value == "try again later."
                || value
                    .strip_prefix("try again at ")
                    .and_then(|time| time.strip_suffix('.'))
                    .is_some_and(clock_with_optional_date)
        }
        "zone" => only(|c| c.is_ascii_alphanumeric() || "_/+-".contains(c)),
        "name" => only(|c| !c.is_whitespace() && !"'\"`".contains(c)),
        "gemini_model" => value == "all Pro models" || hole_accepts("name", value),
        "num" => only(|c| c.is_ascii_digit() || c == '.'),
        "wait" => only(|c| c.is_ascii_digit() || " dhms".contains(c)),
        "spinner" => only(|c| ('\u{2800}'..='\u{28ff}').contains(&c) || "■⬝".contains(c)),
        "text" => !value.is_empty(),
        _ => false,
    }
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
    iter::once(0)
        .chain(value.match_indices(' ').map(|(index, _)| index + 1))
        .any(|start| {
            parse_leading_clock(&value[start..]).is_some_and(|(_, _, rest)| rest.is_empty())
                && value[..start].split([' ', ',']).all(date)
        })
}

fn parse_leading_clock(text: &str) -> Option<(i32, i32, &str)> {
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

const FIVE_HOUR_LIMIT_MARKERS: [&str; 4] = [
    "5-hour limit",
    "session limit",
    "Usage limit reached ·",
    "Usage limit reached again ·",
];
const FURTHEST_FIVE_HOUR_RESET_MS: i64 = (5 * 60 + 10) * 60_000;

pub(crate) fn reset_at_ms(message: &str, now_ms: i64) -> Option<i64> {
    reset_in_zone(message, now_ms, machine_iana_zone().as_deref())
}

fn reset_in_zone(message: &str, now_ms: i64, local: Option<&str>) -> Option<i64> {
    let message = collapse_spacing_and_apostrophes(message);
    let start = [
        "resets ",
        "Resets ",
        "automatically at ",
        "try again at ",
        "Try again at ",
    ]
    .iter()
    .filter_map(|marker| message.rfind(marker).map(|index| index + marker.len()))
    .max()?;
    let (hour, minute, mut rest) = parse_leading_clock(&message[start..])?;
    if let Some(named) = rest.strip_prefix(" (") {
        let (zone, after) = named.split_once(')')?;
        if Some(zone) != local {
            return None;
        }
        rest = after;
    }
    if !(rest.is_empty() || rest == "." || rest.starts_with(" · ")) {
        return None;
    }
    let reset = next_occurrence_ms(hour, minute, now_ms)?;
    let in_five_hour_window = FIVE_HOUR_LIMIT_MARKERS
        .iter()
        .any(|marker| message.contains(marker));
    (!in_five_hour_window || reset - now_ms <= FURTHEST_FIVE_HOUR_RESET_MS).then_some(reset)
}

fn next_occurrence_ms(hour: i32, minute: i32, now_ms: i64) -> Option<i64> {
    let now = now_ms.div_euclid(1000) as libc::time_t;
    let today = local_calendar(now_ms)?;
    (0..=1).find_map(|days| {
        let mut calendar = today;
        calendar.tm_mday += days;
        calendar.tm_hour = hour;
        calendar.tm_min = minute;
        calendar.tm_sec = 0;
        calendar.tm_isdst = -1;
        // SAFETY: mktime reads and normalizes an initialized structure.
        let seconds = unsafe { libc::mktime(&mut calendar) };
        (seconds > now).then(|| seconds as i64 * 1000)
    })
}

fn machine_iana_zone() -> Option<String> {
    let zone = match env::var("TZ") {
        Ok(zone) if zone.is_empty() => return Some("UTC".into()),
        Ok(zone) => zone,
        Err(_) => fs::read_link("/etc/localtime").ok()?.to_str()?.to_owned(),
    };
    let zone = zone.trim_start_matches(':');
    Some(
        zone.split_once("zoneinfo/")
            .map_or(zone, |(_, name)| name)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests;
