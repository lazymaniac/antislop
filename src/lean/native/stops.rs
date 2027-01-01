use crate::config::ProviderKind;
use std::collections::HashMap;

use super::{reset_time, store};

/// A provider-limit line, with its reset when that is a known future instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LimitBlock {
    pub raw_line: String,
    pub reset_at_ms: Option<i64>,
}

impl LimitBlock {
    fn at(raw: &str, now_ms: i64) -> Self {
        Self {
            raw_line: raw.to_owned(),
            reset_at_ms: reset_time::next_reset_ms(raw, now_ms),
        }
    }
}

/// Stable causes in persisted diagnostics. Raw provider text follows the marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCause {
    ProviderLimit,
    LoginRequired,
    UnexpectedDialog,
    ProcessExit,
    Cancelled,
}
impl StopCause {
    pub(crate) fn marker(self) -> &'static str {
        match self {
            Self::ProviderLimit => "provider_limit",
            Self::LoginRequired => "login_required",
            Self::UnexpectedDialog => "unexpected_dialog",
            Self::ProcessExit => "process_exit",
            Self::Cancelled => "cancelled",
        }
    }
    pub(crate) fn diagnostic(self, detail: impl std::fmt::Display) -> crate::Error {
        super::invalid(format!("[{}] {detail}", self.marker()))
    }
}

/// Recognize operational UI lines, not an agent's discussion of limits or permissions.
/// Prefix checks deliberately reject quoted reports, code and prose around a marker.
#[cfg(test)]
fn screen_stop(provider: ProviderKind, screen: &str) -> Option<StopCause> {
    screen
        .lines()
        .find_map(|line| line_stop(provider, &normalize(line)))
}

/// Stop lines counted by their text, for telling output printed since a prompt
/// from the same text replayed earlier (a resumed session shows its history).
pub(crate) type StopLines = HashMap<String, usize>;

pub(crate) fn stop_lines(provider: ProviderKind, screen: &str) -> StopLines {
    let mut counts = StopLines::new();
    for line in screen.lines().map(normalize) {
        if line_stop(provider, &line).is_some() {
            *counts.entry(line).or_default() += 1;
        }
    }
    counts
}

/// A stop the CLI shows in response to the current prompt. Before a prompt was
/// typed (`baseline` is `None`), a provider limit can only be replayed history,
/// while a login or dialog is the live startup screen. After it, a stop line
/// counts only when the whole terminal (`buffer`, read only when the tail shows
/// a stop) holds more copies of it than when the prompt was typed: an identical
/// message printed again, in the same limit window, is still new output.
pub(crate) fn fresh_stop(
    provider: ProviderKind,
    tail: &str,
    baseline: Option<&StopLines>,
    buffer: impl FnOnce() -> String,
) -> Option<StopCause> {
    let shown = tail
        .lines()
        .map(normalize)
        .filter_map(|line| line_stop(provider, &line).map(|cause| (line, cause)))
        .collect::<Vec<_>>();
    if shown.is_empty() {
        return None;
    }
    let Some(baseline) = baseline else {
        return shown
            .into_iter()
            .map(|(_, cause)| cause)
            .find(|cause| *cause != StopCause::ProviderLimit);
    };
    let current = stop_lines(provider, &buffer());
    shown.into_iter().find_map(|(line, cause)| {
        let before = baseline.get(&line).copied().unwrap_or(0);
        (current.get(&line).copied().unwrap_or(0) > before).then_some(cause)
    })
}

/// Whether the tail shows a provider-limit line at all, fresh or not.
/// Agent prose and quoted reports do not count, as in `line_stop`.
pub(crate) fn limit_showing(provider: ProviderKind, tail: &str) -> bool {
    limits(provider, tail).next().is_some()
}

/// The first fresh provider-limit line in `tail`, mirroring `fresh_stop`
/// but only for limits: before a prompt (`baseline` is `None`) a limit
/// is replayed history and never fresh, and after it a line counts only
/// when the whole terminal holds more copies than at prompt time.
pub(crate) fn fresh_limit(
    provider: ProviderKind,
    tail: &str,
    baseline: Option<&StopLines>,
    buffer: impl FnOnce() -> String,
) -> Option<LimitBlock> {
    let baseline = baseline?;
    if !limit_showing(provider, tail) {
        return None;
    }
    limit_beyond(provider, tail, &buffer(), baseline, store::now_ms())
}

/// The first limit line in `tail` that `buffer` holds more copies of than
/// `baseline`, with its reset read at `now_ms`.
pub(crate) fn limit_beyond(
    provider: ProviderKind,
    tail: &str,
    buffer: &str,
    baseline: &StopLines,
    now_ms: i64,
) -> Option<LimitBlock> {
    let current = stop_lines(provider, buffer);
    limits(provider, tail)
        .find(|(_, line)| {
            current.get(line).copied().unwrap_or(0) > baseline.get(line).copied().unwrap_or(0)
        })
        .map(|(raw, _)| LimitBlock::at(raw, now_ms))
}

/// The limit line printed last in `buffer`, whether replayed or new.
pub(crate) fn latest_limit(
    provider: ProviderKind,
    buffer: &str,
    now_ms: i64,
) -> Option<LimitBlock> {
    limits(provider, buffer)
        .last()
        .map(|(raw, _)| LimitBlock::at(raw, now_ms))
}

/// Whether the row belongs to a login screen or dialog, by its words alone.
pub(crate) fn asks_user(provider: ProviderKind, row: &str) -> bool {
    let cause = line_stop(provider, &normalize(row));
    cause.is_some_and(|cause| cause != StopCause::ProviderLimit)
}

/// Limit lines in `text` as printed, each with its normalized form.
fn limits(provider: ProviderKind, text: &str) -> impl Iterator<Item = (&str, String)> {
    text.lines()
        .map(|raw| (raw.trim(), normalize(raw)))
        .filter(move |(_, line)| line_stop(provider, line) == Some(StopCause::ProviderLimit))
}

fn normalize(line: &str) -> String {
    line.trim()
        .trim_start_matches(['│', '┃', '╭', '╰', '❯', '⎿', '■'])
        .trim()
        .to_ascii_lowercase()
}

fn line_stop(provider: ProviderKind, line: &str) -> Option<StopCause> {
    let limit = match provider {
        ProviderKind::Claude => {
            line.starts_with("you've hit your 5-hour limit")
                || line.starts_with("you’ve hit your 5-hour limit")
                || line.starts_with("you've hit your usage limit")
                || line.starts_with("you've hit your weekly limit")
        }
        ProviderKind::Codex => {
            line.starts_with("you've hit your usage limit")
                || line.starts_with("you have hit your usage limit")
        }
        _ => {
            line.starts_with("error: quota exceeded")
                || line.starts_with("error: rate limit exceeded")
                || line.starts_with("error: 429")
        }
    };
    if limit {
        return Some(StopCause::ProviderLimit);
    }
    if line.starts_with("not logged in")
        || line.starts_with("error: not logged in")
        || line.starts_with("authentication required")
        || line.starts_with("please sign in to continue")
        || line.starts_with("select login method")
        || line.starts_with("please log in to ")
        || line.starts_with("how would you like to authenticate")
    {
        return Some(StopCause::LoginRequired);
    }
    // Gemini's sign-in box is taller than the screen tail checked here,
    // so its question can scroll out of view; its foot cannot.
    if provider == ProviderKind::Gemini
        && (line.starts_with("failed to sign in.")
            || line.starts_with("terms of services and privacy notice for gemini cli"))
    {
        return Some(StopCause::LoginRequired);
    }
    if provider == ProviderKind::Codex && line.starts_with("message exceeds the maximum length") {
        return Some(StopCause::UnexpectedDialog);
    }
    if line.starts_with("do you want to allow ")
        || line.starts_with("would you like to run the following command?")
        || line.starts_with("do you trust the files in this folder?")
        || line.starts_with("permission required")
    {
        return Some(StopCause::UnexpectedDialog);
    }
    None
}

/// The row of the menu a CLI opens for a limit that is active now. Only Claude
/// has one; the text is that of its rate-limit options menu (2.1.356).
pub(crate) fn live_status(provider: ProviderKind, tail: &str) -> Option<&str> {
    if provider != ProviderKind::Claude {
        return None;
    }
    tail.lines().map(str::trim).find(|line| {
        line.trim_start_matches(['│', '❯', ' '])
            .split_once(". ")
            .is_some_and(|(number, label)| {
                number.parse::<u8>().is_ok()
                    && label.starts_with("Stop and wait for limit to reset")
            })
    })
}

/// The limit a live quota menu in `tail` belongs to: the line printed last, or
/// the menu row itself (with no known reset) when the line is gone.
pub(crate) fn live_limit(
    provider: ProviderKind,
    tail: &str,
    buffer: impl FnOnce() -> String,
    now_ms: i64,
) -> Option<(LimitBlock, &str)> {
    let status = live_status(provider, tail)?;
    let limit =
        latest_limit(provider, &buffer(), now_ms).unwrap_or_else(|| LimitBlock::at(status, now_ms));
    Some((limit, status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{Timestamp, ToSpan, tz::TimeZone};
    #[test]
    fn operational_limits_are_distinct_from_agent_prose() {
        assert_eq!(
            screen_stop(
                ProviderKind::Claude,
                "You've hit your 5-hour limit · resets 4pm (Europe/Warsaw)"
            ),
            Some(StopCause::ProviderLimit)
        );
        assert_eq!(
            screen_stop(
                ProviderKind::Claude,
                "⎿  You've hit your 5-hour limit · resets 4pm"
            ),
            Some(StopCause::ProviderLimit)
        );
        assert_eq!(
            screen_stop(
                ProviderKind::Codex,
                "■ Message exceeds the maximum length of 1048576 characters (2456553 provided)."
            ),
            Some(StopCause::UnexpectedDialog)
        );
        assert_eq!(
            screen_stop(
                ProviderKind::Codex,
                "The error was: Message exceeds the maximum length"
            ),
            None
        );
        for text in [
            "The code mentions permission and rate limits.",
            "The error was: You've hit your 5-hour limit",
            "`You've hit your 5-hour limit`",
            "No permission required for this command.",
        ] {
            assert_eq!(screen_stop(ProviderKind::Claude, text), None);
        }
        assert_eq!(
            screen_stop(ProviderKind::Claude, "Do you want to allow Bash?"),
            Some(StopCause::UnexpectedDialog)
        );
    }

    #[test]
    fn a_gemini_sign_in_box_stops_the_turn_from_its_foot() {
        let screen = include_str!("../../../tests/fixtures/approvals/gemini/auth_live.txt");
        let lines: Vec<&str> = screen.lines().collect();
        // The runtime checks only the screen's tail, where the question is gone.
        let tail = lines[lines.len() - crate::lean::native::SCREEN_LINES..].join("\n");
        assert!(!tail.contains("How would you like to authenticate"));
        assert_eq!(
            screen_stop(ProviderKind::Gemini, &tail),
            Some(StopCause::LoginRequired)
        );
        assert_eq!(
            screen_stop(ProviderKind::Claude, "Failed to sign in. Message: offline"),
            None
        );
    }

    #[test]
    fn fresh_limit_returns_the_raw_line_and_parsed_reset_only_when_fresh() {
        let claude = ProviderKind::Claude;
        let now = store::now_ms();
        // A named-zone line retains its raw text and is parsed in that zone.
        let history = format!("> earlier prompt\n{OLD}");
        const OLD: &str =
            "  \u{23bf}  You've hit your 5-hour limit \u{b7} resets 1:10pm (Europe/Warsaw)";
        let baseline = stop_lines(claude, &history);
        let working = format!("{history}\n> new prompt\n\u{25cf} Working");
        assert_eq!(
            fresh_limit(claude, &working, Some(&baseline), || working.clone()),
            None
        );
        let repeated = format!("{working}\n{OLD}");
        let block = fresh_limit(claude, &repeated, Some(&baseline), || repeated.clone())
            .expect("repeated limit is fresh");
        assert_eq!(block.raw_line.trim(), OLD.trim());
        assert_eq!(
            block.reset_at_ms,
            reset_time::next_reset_ms(OLD, now),
            "the named zone is parsed in its own calendar"
        );
        // Before a prompt, a limit is replayed history, never fresh.
        assert_eq!(fresh_limit(claude, &history, None, String::new), None);
        // Agent prose is not a limit.
        assert_eq!(
            fresh_limit(
                claude,
                "The code mentions a 5-hour limit.",
                Some(&baseline),
                String::new
            ),
            None
        );
        // A fresh unqualified future reset parses to a future instant
        // (skipped only in the last minute of the day, when no wall time
        // today is still future).
        if let Some(time) = future_time(now) {
            let future =
                format!("{working}\n\u{23bf}  You've hit your 5-hour limit \u{b7} resets {time}");
            let block = fresh_limit(claude, &future, Some(&baseline), || future.clone())
                .expect("new limit is fresh");
            assert!(block.reset_at_ms.is_some_and(|ms| ms > now), "{block:?}");
            assert!(block.raw_line.contains("resets"));
        }
    }

    fn future_time(now_ms: i64) -> Option<String> {
        // The next minute today, formatted as the CLIs show it; `None`
        // in the last minute of the day, when nothing today is future.
        let now = Timestamp::from_millisecond(now_ms)
            .unwrap()
            .to_zoned(TimeZone::system());
        let next = now.checked_add(1.minute()).unwrap();
        (next.date() == now.date()).then(|| next.strftime("%-I:%M%P").to_string())
    }

    #[test]
    fn limit_showing_reports_a_limit_line_in_the_tail() {
        assert!(limit_showing(
            ProviderKind::Claude,
            "working\n\u{23bf}  You've hit your 5-hour limit \u{b7} resets 4pm"
        ));
        assert!(!limit_showing(
            ProviderKind::Claude,
            "The error was: You've hit your 5-hour limit"
        ));
        assert!(!limit_showing(ProviderKind::Claude, "working"));
    }

    #[test]
    fn live_limit_reads_the_scrollback_only_under_a_quota_menu() {
        let claude = ProviderKind::Claude;
        let line = "⎿  You've hit your 5-hour limit · resets 4pm";
        let unread = || panic!("the scrollback was read without a menu");
        assert_eq!(live_limit(claude, line, unread, 0), None);
        let menu = "❯ 1. Stop and wait for limit to reset";
        let (limit, status) = live_limit(claude, menu, || format!("{line}\n{menu}"), 0).unwrap();
        assert_eq!((limit.raw_line.as_str(), status), (line, menu));
    }

    #[test]
    fn a_limit_replayed_by_a_resumed_session_is_not_a_stop_but_a_new_one_is() {
        let old = "  ⎿  You've hit your 5-hour limit · resets 1:10pm (Europe/Warsaw)";
        let history = format!("> earlier prompt\n{old}\n❯");
        let claude = ProviderKind::Claude;
        // Before a prompt is typed the replayed limit is history; a live
        // startup dialog still stops.
        assert_eq!(fresh_stop(claude, &history, None, String::new), None);
        assert_eq!(
            fresh_stop(claude, "Do you want to allow Bash?", None, String::new),
            Some(StopCause::UnexpectedDialog)
        );
        let baseline = stop_lines(claude, &history);
        let working = format!("{history}\n> new prompt\n● Working");
        assert_eq!(
            fresh_stop(claude, &working, Some(&baseline), || working.clone()),
            None
        );
        // The same limit window prints the same message again.
        let repeated = format!("{working}\n{old}");
        assert_eq!(
            fresh_stop(claude, &repeated, Some(&baseline), || repeated.clone()),
            Some(StopCause::ProviderLimit)
        );
        let later = format!("{working}\n⎿  You've hit your 5-hour limit · resets 6pm");
        assert_eq!(
            fresh_stop(claude, &later, Some(&baseline), || later.clone()),
            Some(StopCause::ProviderLimit)
        );
        // An old line still in the tail does not hide a different new stop.
        let login = format!("{history}\nNot logged in · Please run /login");
        assert_eq!(
            fresh_stop(claude, &login, Some(&baseline), || login.clone()),
            Some(StopCause::LoginRequired)
        );
    }
}
