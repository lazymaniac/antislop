use super::claude_quota::begins_with_limit_note;
use super::collapse_spacing_and_apostrophes;
use super::matcher::parse_leading_clock;
use crate::lean::local_time::local_calendar;
use std::{env, fs};

const RESET_MARKERS: [&str; 6] = [
    "resets ",
    "Resets ",
    "automatically at ",
    "try again at ",
    "Try again at ",
    // Codex's closing advice without a time. As the last marker it keeps a time
    // earlier in the sentence, which a server can word, from counting.
    "try again later",
];
const FIVE_HOUR_LIMIT_MARKERS: [&str; 4] = [
    "5-hour limit",
    "session limit",
    "Usage limit reached ·",
    "Usage limit reached again ·",
];
const FURTHEST_FIVE_HOUR_RESET_MS: i64 = (5 * 60 + 10) * 60_000;

pub(super) fn reset_at_ms(message: &str, now_ms: i64) -> Option<i64> {
    reset_in_zone(message, now_ms, machine_iana_zone().as_deref())
}

pub(super) fn reset_in_zone(message: &str, now_ms: i64, local: Option<&str>) -> Option<i64> {
    let message = collapse_spacing_and_apostrophes(message);
    let start = RESET_MARKERS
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
    if !(rest.is_empty() || rest == "." || rest.starts_with(" · ") || begins_with_limit_note(rest))
    {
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

pub(super) fn machine_iana_zone() -> Option<String> {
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
