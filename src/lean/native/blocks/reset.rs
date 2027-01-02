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
/// How long after a clock time without a date it still names the reset that is
/// due now. A provider cuts the seconds off and can refuse until they are over.
const JUST_PASSED_MS: i64 = 10 * 60_000;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub(super) fn reset_at_ms(message: &str, now_ms: i64) -> Option<i64> {
    reset_in_zone(message, now_ms, machine_iana_zone().as_deref())
}

pub(super) fn reset_in_zone(message: &str, now_ms: i64, local: Option<&str>) -> Option<i64> {
    let message = collapse_spacing_and_apostrophes(message);
    let start = RESET_MARKERS
        .iter()
        .filter_map(|marker| message.rfind(marker).map(|index| index + marker.len()))
        .max()?;
    let date = parse_leading_date(&message[start..]);
    let time = date.map_or(&message[start..], |(_, time)| time);
    let (hour, minute, mut rest) = parse_leading_clock(time)?;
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
    let reset = match date {
        Some((date, _)) => on_date_ms(date, hour, minute, now_ms)?,
        None => next_occurrence_ms(hour, minute, now_ms)?,
    };
    let in_five_hour_window = FIVE_HOUR_LIMIT_MARKERS
        .iter()
        .any(|marker| message.contains(marker));
    (!in_five_hour_window || reset - now_ms <= FURTHEST_FIVE_HOUR_RESET_MS).then_some(reset)
}

/// The year, month from zero and day that Codex puts before the time of a reset
/// on another day, like `Jan 2nd, 2027 3:01 AM`, and the text after them.
fn parse_leading_date(text: &str) -> Option<([i32; 3], &str)> {
    let (month, rest) = text.split_once(' ')?;
    let (day, rest) = rest.split_once(", ")?;
    let (year, rest) = rest.split_once(' ')?;
    let month = MONTHS.iter().position(|name| *name == month)?;
    let day = day.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    Some(([year.parse().ok()?, month as i32, day.parse().ok()?], rest))
}

/// The time on that local date, when it exists and is still to come.
fn on_date_ms([year, month, day]: [i32; 3], hour: i32, minute: i32, now_ms: i64) -> Option<i64> {
    let mut calendar = local_calendar(now_ms)?;
    calendar.tm_year = year.checked_sub(1900)?;
    calendar.tm_mon = month;
    calendar.tm_mday = day;
    let (reset, set) = local_ms(calendar, hour, minute);
    (reset > now_ms && (set.tm_mon, set.tm_mday) == (month, day)).then_some(reset)
}

fn next_occurrence_ms(hour: i32, minute: i32, now_ms: i64) -> Option<i64> {
    let mut day = local_calendar(now_ms)?;
    let (today, _) = local_ms(day, hour, minute);
    if today > now_ms {
        return Some(today);
    }
    day.tm_mday += 1;
    let (tomorrow, _) = local_ms(day, hour, minute);
    (now_ms - today >= JUST_PASSED_MS && tomorrow > now_ms).then_some(tomorrow)
}

/// The time on the local day of `calendar`, and that day as it is then.
fn local_ms(mut calendar: libc::tm, hour: i32, minute: i32) -> (i64, libc::tm) {
    calendar.tm_hour = hour;
    calendar.tm_min = minute;
    calendar.tm_sec = 0;
    calendar.tm_isdst = -1;
    // SAFETY: mktime reads and normalizes an initialized structure.
    let seconds = unsafe { libc::mktime(&mut calendar) };
    (seconds as i64 * 1000, calendar)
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
