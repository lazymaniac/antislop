//! Pure parsing of provider reset times shown on a provider-limit line.
//!
//! A reset is interpreted in the zone explicitly named by the provider, or
//! in the process's local zone when no zone is named.  The conversion uses
//! the calendar date of `now_ms` *in that destination zone*.  Civil times in
//! a DST gap or fold are rejected rather than silently choosing an offset.

use jiff::Timestamp;
use jiff::tz::{TimeZone, TimeZoneDatabase};
use std::time::Duration;

/// How long a parked turn waits before probing, and how often it probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParkTiming {
    /// Grace period after the reset instant before the first probe.
    pub grace: Duration,
    /// Interval between probes while the limit is still showing.
    pub poll: Duration,
}

impl ParkTiming {
    pub const DEFAULT_GRACE_SECS: u64 = 30;
    pub const DEFAULT_POLL_SECS: u64 = 60;

    pub fn new(grace: Duration, poll: Duration) -> Self {
        Self { grace, poll }
    }

    /// Read the environment on every call, so each park entry uses the
    /// values current at that moment. Unparseable or zero values fall
    /// back to the defaults.
    pub fn from_env() -> Self {
        Self {
            grace: env_secs("ANTISLOP_PARK_GRACE_SECS", Self::DEFAULT_GRACE_SECS),
            poll: env_secs("ANTISLOP_PARK_POLL_SECS", Self::DEFAULT_POLL_SECS),
        }
    }

    pub fn current() -> Self {
        Self::from_env()
    }

    pub fn grace_secs(&self) -> u64 {
        self.grace.as_secs()
    }

    pub fn poll_secs(&self) -> u64 {
        self.poll.as_secs()
    }
}

impl Default for ParkTiming {
    fn default() -> Self {
        Self::new(
            Duration::from_secs(Self::DEFAULT_GRACE_SECS),
            Duration::from_secs(Self::DEFAULT_POLL_SECS),
        )
    }
}

fn env_secs(name: &str, default: u64) -> Duration {
    parse_secs(std::env::var(name).ok().as_deref(), default)
}

fn parse_secs(value: Option<&str>, default: u64) -> Duration {
    value
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .map_or(Duration::from_secs(default), Duration::from_secs)
}

/// The future instant named by a `resets` phrase in `line`, as epoch
/// milliseconds.  A parenthesised IANA zone (for example
/// `resets 1:10pm (Europe/Warsaw)`) selects that zone; without one the
/// system-local zone is used.  Past, invalid, unknown-zone, and ambiguous
/// civil times return `None`.
pub fn next_reset_ms(line: &str, now_ms: i64) -> Option<i64> {
    let (hour, minute, zone) = parse_reset(line)?;
    let zone = match zone {
        Some(name) => TimeZoneDatabase::bundled().get(name).ok()?,
        None => TimeZone::try_system().ok()?,
    };
    reset_in_zone(hour, minute, now_ms, zone)
}

/// Parse the provider's clock and optional `(IANA/Zone)` qualifier without
/// changing the spelling of the zone before looking it up.
fn parse_reset(line: &str) -> Option<(u8, u8, Option<&str>)> {
    // Lowercasing is used only to locate the ASCII keyword.  Slice the
    // original line so a zone such as Europe/Warsaw retains its spelling.
    let lowered = line.to_ascii_lowercase();
    let after = &line[lowered.find("resets")? + "resets".len()..];
    let ((hour, minute), rest) = parse_time(after.trim_start())?;
    let rest = rest.trim_start();
    // An unrecognised suffix is not safe to interpret as a local clock.
    let zone = if rest.is_empty() {
        None
    } else {
        let after_open = rest.strip_prefix('(')?;
        let name = after_open[..after_open.find(')')?].trim();
        if name.is_empty() || name.eq_ignore_ascii_case("Etc/Unknown") {
            return None;
        }
        Some(name)
    };
    Some((hour, minute, zone))
}

/// Parse `H[:MM](am|pm)` at the start of `text`, returning the 24-hour
/// `(hour, minute)` and the unconsumed remainder.
fn parse_time(text: &str) -> Option<((u8, u8), &str)> {
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == 0 {
        return None;
    }
    let hour: u8 = text[..idx].parse().ok()?;
    let mut minute: u8 = 0;
    let mut rest = &text[idx..];
    if let Some(after_colon) = rest.strip_prefix(':') {
        let mut m_idx = 0;
        while m_idx < after_colon.len() && after_colon.as_bytes()[m_idx].is_ascii_digit() {
            m_idx += 1;
        }
        if m_idx == 0 || m_idx > 2 {
            return None;
        }
        minute = after_colon[..m_idx].parse().ok()?;
        rest = &after_colon[m_idx..];
    }
    rest = rest.trim_start();
    // `get` rather than slicing: a truncated line can hold a multibyte
    // character where the meridiem belongs.
    let meridiem = rest.get(..2)?;
    let is_pm = meridiem.eq_ignore_ascii_case("pm");
    if !is_pm && !meridiem.eq_ignore_ascii_case("am") {
        return None;
    }
    let after = &rest[2..];
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    let hour24 = match (hour, is_pm) {
        (12, false) => 0,
        (12, true) => 12,
        (hour, false) => hour,
        (hour, true) => hour + 12,
    };
    Some(((hour24, minute), after))
}

/// Convert a civil clock on the supplied epoch's date in `zone`.  Jiff's
/// `unambiguous` is intentional: its convenient conversion APIs choose an
/// offset for a gap or fold, which would make an uncertain reset look known.
fn reset_in_zone(hour: u8, minute: u8, now_ms: i64, zone: TimeZone) -> Option<i64> {
    let now = Timestamp::from_millisecond(now_ms).ok()?;
    let date = now.to_zoned(zone.clone()).datetime().date();
    let civil = date.at(hour as i8, minute as i8, 0, 0);
    let candidate = zone
        .to_ambiguous_zoned(civil)
        .unambiguous()
        .ok()?
        .timestamp()
        .as_millisecond();
    (candidate > now_ms).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }

    fn warsaw() -> TimeZone {
        TimeZoneDatabase::bundled().get("Europe/Warsaw").unwrap()
    }

    #[test]
    fn future_local_clocks_include_noon_and_midnight() {
        let zone = TimeZone::UTC;
        let now = ms("2026-07-15T10:00:00Z");
        assert_eq!(
            reset_in_zone(16, 0, now, zone.clone()),
            Some(ms("2026-07-15T16:00:00Z"))
        );
        assert_eq!(
            reset_in_zone(13, 10, ms("2026-07-15T12:00:00Z"), zone.clone()),
            Some(ms("2026-07-15T13:10:00Z"))
        );
        assert_eq!(
            reset_in_zone(12, 0, ms("2026-07-15T11:00:00Z"), zone.clone()),
            Some(ms("2026-07-15T12:00:00Z"))
        );
        assert_eq!(
            reset_in_zone(0, 0, ms("2026-07-14T23:00:00Z"), zone.clone()),
            None,
            "the same UTC date's midnight is already past"
        );
        assert_eq!(parse_time("12am").unwrap().0, (0, 0));
        assert_eq!(parse_time("12pm").unwrap().0, (12, 0));
        assert_eq!(
            reset_in_zone(0, 0, ms("2026-07-15T01:00:00Z"), TimeZone::UTC),
            None,
            "midnight on the supplied zone-local date is already past"
        );
        // The public parser accepts both meridiem spellings and spacing.
        assert!(parse_reset("resets 4 PM").is_some());
        assert!(parse_reset("resets 1:10pm").is_some());
        if let Ok(zone) = TimeZone::try_system() {
            let local_now = zone
                .to_ambiguous_zoned(jiff::civil::date(2026, 1, 15).at(10, 0, 0, 0))
                .unambiguous()
                .unwrap()
                .timestamp()
                .as_millisecond();
            assert_eq!(
                next_reset_ms("resets 4pm", local_now),
                reset_in_zone(16, 0, local_now, zone)
            );
        }
    }

    #[test]
    fn named_zone_uses_its_own_date_and_winter_summer_offsets() {
        // 13:10 in Warsaw is 12:10 UTC in winter and 11:10 UTC in summer.
        assert_eq!(
            next_reset_ms("resets 1:10pm (Europe/Warsaw)", ms("2026-01-15T10:00:00Z")),
            Some(ms("2026-01-15T12:10:00Z"))
        );
        assert_eq!(
            next_reset_ms("resets 1:10pm (Europe/Warsaw)", ms("2026-07-14T22:30:00Z")),
            Some(ms("2026-07-15T11:10:00Z"))
        );
        // At 22:30 UTC it is already July 15 in Warsaw.  A reset earlier
        // that zone-local day must not be rolled into the next day.
        assert_eq!(
            next_reset_ms("resets 1:10am (Europe/Warsaw)", ms("2026-07-14T22:30:00Z")),
            Some(ms("2026-07-14T23:10:00Z"))
        );
        assert_eq!(
            next_reset_ms("resets 1:10am (Europe/Warsaw)", ms("2026-07-14T23:30:00Z")),
            None
        );
    }

    #[test]
    fn past_invalid_unknown_and_ambiguous_clocks_are_conservative() {
        let zone = warsaw();
        assert_eq!(
            reset_in_zone(16, 0, ms("2026-01-15T16:00:00Z"), zone.clone()),
            None
        );
        assert_eq!(
            reset_in_zone(16, 0, ms("2026-01-15T17:00:00Z"), zone.clone()),
            None
        );
        assert_eq!(
            next_reset_ms("resets 25pm", ms("2026-01-15T10:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets 4:99pm", ms("2026-01-15T10:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets 13pm", ms("2026-01-15T10:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets soon", ms("2026-01-15T10:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets 1:10pm (Mars/Olympus)", ms("2026-01-15T10:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets 1:10pm (Etc/Unknown)", ms("2026-01-15T10:00:00Z")),
            None
        );
        // Warsaw springs forward at 02:00 and folds back at 03:00 on these
        // dates.  Neither occurrence is a single known instant.
        assert_eq!(
            next_reset_ms("resets 2:30am (Europe/Warsaw)", ms("2026-03-29T00:00:00Z")),
            None
        );
        assert_eq!(
            next_reset_ms("resets 2:30am (Europe/Warsaw)", ms("2026-10-25T00:00:00Z")),
            None
        );
        // The helper also rejects a gap/fold when called directly with a
        // fixed zone, independently of the process's local zone.
        assert_eq!(
            reset_in_zone(2, 30, ms("2026-03-29T00:00:00Z"), zone.clone()),
            None
        );
        assert_eq!(reset_in_zone(2, 30, ms("2026-10-25T00:00:00Z"), zone), None);
    }

    #[test]
    fn a_multibyte_character_in_place_of_the_meridiem_is_unknown() {
        for suffix in ["4\u{2026} ", "4\u{2019}", "4a\u{2026}", "4:10\u{2026}"] {
            let line = format!("You've hit your usage limit \u{b7} resets {suffix}");
            assert_eq!(next_reset_ms(&line, 0), None, "{line}");
        }
    }

    #[test]
    fn park_timing_values_fall_back_to_the_defaults() {
        assert_eq!(parse_secs(Some(" 5 "), 30), Duration::from_secs(5));
        for value in [None, Some("not-a-number"), Some("0")] {
            assert_eq!(parse_secs(value, 60), Duration::from_secs(60));
        }
        assert_eq!(
            ParkTiming::default(),
            ParkTiming::new(Duration::from_secs(30), Duration::from_secs(60))
        );
    }
}
