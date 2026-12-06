use crate::config::ProviderKind;
use std::collections::HashMap;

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

#[cfg(test)]
mod tests {
    use super::*;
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
