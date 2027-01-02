use super::approvals::is_rule;
use crate::config::ProviderKind;
use std::time::{Duration, Instant};

const BRAILLE_SPINNERS: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// An agent that cannot do what it is reminded of is not asked without end.
const MOST_REMINDERS: u8 = 3;
/// How long a reminder waits for a command that the agent left running.
const LATER: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Tracker {
    saw_work: bool,
    reminded: bool,
    reminders: u8,
    not_before: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScreenState {
    Working,
    Ready,
    Unknown,
}

impl Tracker {
    /// True once for each ready state that follows recognized work.
    pub(super) fn observe(
        &mut self,
        provider: ProviderKind,
        screen: &str,
        approval_open: bool,
        paused: bool,
    ) -> bool {
        if approval_open {
            return false;
        }
        self.observe_state(classify(provider, screen), paused)
    }

    /// The adapter's generation proves work occurred even when it completed
    /// between two screen polls. Pi's editor glyphs are not readiness signals.
    pub(super) fn observe_pi(&mut self, idle: bool, paused: bool) -> bool {
        self.saw_work = true;
        self.observe_state(
            if idle {
                ScreenState::Ready
            } else {
                ScreenState::Working
            },
            paused,
        )
    }

    fn observe_state(&mut self, state: ScreenState, paused: bool) -> bool {
        match state {
            ScreenState::Working => {
                self.saw_work = true;
                self.reminded = false;
                false
            }
            ScreenState::Ready if self.is_due() && !paused => {
                self.reminded = true;
                self.reminders += 1;
                true
            }
            ScreenState::Ready | ScreenState::Unknown => false,
        }
    }

    fn is_due(&self) -> bool {
        self.saw_work
            && !self.reminded
            && self.reminders < MOST_REMINDERS
            && self.not_before.is_none_or(|time| Instant::now() >= time)
    }

    /// Takes back the reminder that was just due: the agent waits for a command
    /// of its own, whose end wakes it.
    pub(super) fn remind_later(&mut self) {
        self.reminded = false;
        self.reminders -= 1;
        self.not_before = Some(Instant::now() + LATER);
    }
}

pub(super) fn classify(provider: ProviderKind, screen: &str) -> ScreenState {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return ScreenState::Unknown;
    }
    if provider == ProviderKind::Claude
        && let Some(state) = claude_composer(&lines)
    {
        return state;
    }
    if provider == ProviderKind::Codex
        && let Some(state) = codex_composer(&lines)
    {
        return state;
    }
    // Provider status and animation rows sit beside the input line. Older
    // assistant messages often remain visible above it and are not activity.
    let recent = lines.iter().rev().take(2).copied().collect::<Vec<_>>();
    if recent.iter().any(|line| is_work_signal(provider, line)) {
        return ScreenState::Working;
    }
    if is_ready_prompt(provider, lines[lines.len() - 1]) {
        ScreenState::Ready
    } else {
        ScreenState::Unknown
    }
}

/// What the rows around Claude Code's empty input line tell. It stands between two
/// rules. Under it come the user's own status line and the mode, which names the
/// key that interrupts while Claude works.
fn claude_composer(lines: &[&str]) -> Option<ScreenState> {
    let input = lines
        .iter()
        .rposition(|line| is_ready_prompt(ProviderKind::Claude, line))?;
    let above = lines[..input].last()?;
    let (below, footer) = lines[input + 1..].split_first()?;
    if !is_rule(above) || !is_rule(below) {
        return None;
    }
    let works = footer.iter().any(|line| line.contains("esc to interrupt"));
    Some(match works {
        true => ScreenState::Working,
        false => ScreenState::Ready,
    })
}

/// What the rows above Codex's empty input line tell, when its own status rows
/// stand below it. While it works the last marked row above names the key that
/// interrupts.
fn codex_composer(lines: &[&str]) -> Option<ScreenState> {
    let input = lines
        .iter()
        .rposition(|line| is_composer(ProviderKind::Codex, line))?;
    if input + 1 == lines.len() && is_ready_prompt(ProviderKind::Codex, lines[input]) {
        return None;
    }
    let status = lines[..input]
        .iter()
        .rfind(|line| line.starts_with(['•', '◦']));
    let works = status.is_some_and(|line| line.contains("esc to interrupt"));
    Some(match works {
        true => ScreenState::Working,
        false => ScreenState::Ready,
    })
}

pub(super) fn is_ready_prompt(provider: ProviderKind, line: &str) -> bool {
    let line = line.trim();
    match provider {
        ProviderKind::Claude | ProviderKind::Agy | ProviderKind::Opencode => line == "❯",
        ProviderKind::Codex => line == "›",
        ProviderKind::Gemini => line == ">",
        ProviderKind::Pi => false,
    }
}

/// A CLI's own retry status line: a status row that ends with the attempt or the
/// wait it counts, before any key hint. CLIs indent wrapped messages and tool
/// output and mark where each begins, so those are never status rows.
pub(super) fn is_retry_status(line: &str) -> bool {
    let line = line.trim_end().to_ascii_lowercase();
    let text = line.trim_start();
    let hint = ["esc to interrupt", "esc interrupt"]
        .iter()
        .find_map(|hint| text.split_once(hint));
    if hint.is_none() && !is_status_row(&line) {
        return false;
    }
    let mut status = hint.map_or(text, |(status, _)| status);
    if let Some((before, elapsed)) = status.rsplit_once('(')
        && elapsed
            .chars()
            .all(|c| c.is_ascii_digit() || "hms •·)".contains(c))
    {
        status = before;
    }
    let status = status.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    ends_with_attempt(status) || ends_with_wait(status)
}

/// A spinner row, an API error that carries its own retry, or a line that starts
/// at the left edge without the mark of a message, tool output or box.
fn is_status_row(line: &str) -> bool {
    let text = line.trim_start();
    if let Some(output) = text.strip_prefix('⎿') {
        return output.trim_start().starts_with("api error");
    }
    starts_with_spinner(text)
        || !line.starts_with(char::is_whitespace)
            && !text.starts_with(|c| {
                "⏺●•◦✦✧└■∷⚠❯›>".contains(c) || ('\u{2500}'..='\u{257f}').contains(&c)
            })
}

/// A braille frame, or OpenCode's bar of `■⬝` cells. A single `■` followed by
/// text is Codex's error mark, not a bar.
fn starts_with_spinner(text: &str) -> bool {
    let frame = text.split_whitespace().next().unwrap_or_default();
    frame.starts_with(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
        || frame.chars().count() > 1 && frame.chars().all(|c| "■⬝".contains(c))
}

fn ends_with_attempt(status: &str) -> bool {
    status.rsplit_once([' ', '#']).is_some_and(|(lead, count)| {
        let lead = lead.trim_end();
        let counted = count.starts_with(|c: char| c.is_ascii_digit())
            && count.chars().all(|c| c.is_ascii_digit() || c == '/');
        let attempt = lead.ends_with("attempt")
            && ["retry", "reconnect", "trying to reach"]
                .iter()
                .any(|word| lead.contains(word));
        counted && (attempt || lead.ends_with("reconnecting..."))
    })
}

fn ends_with_wait(status: &str) -> bool {
    ["retrying in ", "retry in "].iter().any(|phrase| {
        status.rsplit_once(phrase).is_some_and(|(_, wait)| {
            wait.starts_with(|c: char| c.is_ascii_digit())
                && wait.split_whitespace().all(|word| {
                    let unit = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                    ["", "ms", "s", "m", "h", "second", "seconds", "minutes"].contains(&unit)
                })
        })
    })
}

/// Whether `line` is the provider's empty composer, which it draws only below
/// a finished history. Codex fills an empty one with a fixed placeholder.
pub(super) fn is_composer(provider: ProviderKind, line: &str) -> bool {
    is_ready_prompt(provider, line)
        || (provider == ProviderKind::Codex && line.trim() == "› Ask Codex to do anything")
}

/// Whether a resumed CLI still loads its conversation. Codex connects to its tools
/// and takes input before it has drawn that, with any limit it hit then.
pub(super) fn is_resuming(provider: ProviderKind, screen: &str) -> bool {
    let mut rows = screen.lines().rev().filter(|row| !row.trim().is_empty());
    provider == ProviderKind::Codex
        && rows.any(|row| row.starts_with('›'))
        && rows
            .next()
            .is_some_and(|row| row.trim() == "Resuming session…")
}

fn is_work_signal(provider: ProviderKind, line: &str) -> bool {
    let text_signal = is_status_label(provider, line);
    let animation = match provider {
        ProviderKind::Pi => false,
        ProviderKind::Claude => {
            // Claude uses ⏺ and ⎿ to prefix both active tool calls and their
            // completed output. Only explicit status text or actual spinners
            // can distinguish ongoing work from a finished response.
            ["✻", "✶", "✢", "◐", "◓", "◑", "◒", "● "]
                .iter()
                .any(|mark| line.contains(mark))
                || is_claude_progress(line)
        }
        ProviderKind::Agy => ["✻", "✶", "✢", "⏺", "⎿", "◐", "◓", "◑", "◒", "● "]
            .iter()
            .any(|mark| line.contains(mark)),
        ProviderKind::Codex => {
            ["• ", "◦"].iter().any(|mark| line.contains(mark)) || has_braille_spinner(line)
        }
        ProviderKind::Gemini => {
            ["✦", "✧"].iter().any(|mark| line.contains(mark)) || has_braille_spinner(line)
        }
        ProviderKind::Opencode => {
            has_braille_spinner(line) || ["◐", "◓", "◑", "◒"].iter().any(|mark| line.contains(mark))
        }
    };
    text_signal || animation
}

/// What Claude does now: a frame of its spinner, a few words and "…", then the
/// time in brackets once it has taken a while.
fn is_claude_progress(line: &str) -> bool {
    let text = line.trim().strip_prefix(['·', '✢', '✳', '✶', '✻', '✽']);
    let text = text.and_then(|text| text.strip_prefix(' '));
    text.is_some_and(|text| text.ends_with('…') || text.contains("… ("))
}

fn has_braille_spinner(line: &str) -> bool {
    BRAILLE_SPINNERS.iter().any(|mark| line.contains(mark))
}

fn is_status_label(provider: ProviderKind, line: &str) -> bool {
    let line = line.trim();
    let prefixes: &[&str] = match provider {
        ProviderKind::Claude => &["⏺ "],
        ProviderKind::Agy => &["✻ ", "✶ ", "✢ ", "⏺ "],
        ProviderKind::Codex => &["• ", "◦ "],
        ProviderKind::Gemini => &["✦ ", "✧ "],
        ProviderKind::Opencode | ProviderKind::Pi => &[],
    };
    const LABELS: &[&str] = &[
        "thinking",
        "working",
        "generating",
        "planning",
        "searching",
        "running",
        "executing",
        "reading",
        "writing",
        "tool call",
        "tool use",
    ];
    prefixes.iter().any(|prefix| {
        line.strip_prefix(prefix).is_some_and(|status| {
            let status = status.trim();
            LABELS
                .iter()
                .any(|known| status.eq_ignore_ascii_case(known))
                || status.to_ascii_lowercase().starts_with("waiting for ")
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &str) -> ProviderKind {
        match name {
            "agy" => ProviderKind::Agy,
            "claude" => ProviderKind::Claude,
            "codex" => ProviderKind::Codex,
            "gemini" => ProviderKind::Gemini,
            _ => ProviderKind::Opencode,
        }
    }

    #[test]
    fn only_a_retry_status_line_counts_as_retrying() {
        for status in [
            "Retrying in 5 seconds… (attempt 2/10)",
            "  ⎿  API Error (529) · Retrying in 4s · attempt 3/10",
            "✻ Waiting · will retry in 1m 5s (esc to interrupt)",
            "• Reconnecting... 2/5 (12s • esc to interrupt)",
            "⠦ Trying to reach gemini-2.5-pro (Attempt 2/10)",
            "Rate limit reached. Cooling down... Retrying in 9s (Attempt 2/10)",
            "Model unavailable (attempt 2/10), retrying in 12s",
            "⠋ Provider is overloaded [retrying in 1m 5s attempt #3]   esc interrupt",
            "Free usage exceeded, subscribe to Go [retrying in 2s attempt #1]",
            "■⬝⬝ Provider is overloaded [retrying in 2s attempt #1]",
            "  ■■⬝⬝⬝⬝⬝⬝ Provider is overloaded [retrying in 2s attempt #1]",
        ] {
            assert!(is_retry_status(status), "{status}");
        }
        for text in [
            "⏺ I fixed the code path for retrying uploads.",
            "⏺ The client now backs off, retrying in 5 seconds.",
            "I fixed the code path for retrying uploads.",
            "The upload keeps retrying in the background",
            "The retrying test passed on 3/3",
            "Retrying in 5 seconds is what the old client did",
            "Added a second attempt 2",
            "  sent again, retrying in 5 seconds.",
            "  ⎿  WARN upload failed, retrying in 2s",
            "     WARN upload failed, retrying in 2s",
            "  └ WARN upload failed, retrying in 2s",
            "• The client now backs off, retrying in 5 seconds.",
            "✦ The client now backs off, retrying in 5 seconds.",
            "● The client now backs off, retrying in 5 seconds.",
            "■ The client now backs off, retrying in 5 seconds.",
            "│ WARN upload failed, retrying in 2s │",
        ] {
            assert!(!is_retry_status(text), "{text}");
        }
    }

    #[test]
    fn pi_adapter_idle_is_reminded_once_and_pause_preserves_it() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe_pi(true, true));
        assert!(tracker.observe_pi(true, false));
        assert!(!tracker.observe_pi(true, false));
        assert!(!tracker.observe_pi(false, false));
        assert!(tracker.observe_pi(true, false));
    }

    #[test]
    fn every_supported_cli_requires_work_then_its_ready_prompt() {
        let screens = [
            ("agy", "✻ Thinking\n❯"),
            ("claude", "⏺ Tool use\n❯"),
            ("codex", "• Working\n›"),
            ("gemini", "✦ Thinking\n>"),
            ("opencode", "⠋ Running\n❯"),
        ];
        for (name, screen) in screens {
            let mut tracker = Tracker::default();
            assert!(
                !tracker.observe(provider(name), "❯", false, false),
                "{name} initial prompt"
            );
            assert!(
                !tracker.observe(provider(name), screen, false, false),
                "{name} work"
            );
            assert!(
                tracker.observe(provider(name), screen.lines().last().unwrap(), false, false),
                "{name} ready"
            );
        }
    }

    #[test]
    fn braille_spinner_signals_work_for_codex_gemini_and_opencode() {
        for (provider, prompt) in [
            (ProviderKind::Codex, "›"),
            (ProviderKind::Gemini, ">"),
            (ProviderKind::Opencode, "❯"),
        ] {
            let mut tracker = Tracker::default();
            assert!(!tracker.observe(provider, "⠋", false, false));
            assert!(tracker.observe(provider, prompt, false, false));
        }
    }

    #[test]
    fn silence_approval_and_unknown_screens_do_not_wake_or_reset() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "❯", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "unknown screen", false, false));
        assert!(tracker.observe(ProviderKind::Claude, "❯", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", true, false));
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(tracker.observe(ProviderKind::Claude, "❯", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "unknown screen", false, false));
    }

    #[test]
    fn old_response_markers_do_not_hide_a_ready_prompt() {
        let screen = format!("{}\n{}", "⏺ previous message\ntext\n".repeat(4), "❯");
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(tracker.observe(ProviderKind::Claude, &screen, false, false));
    }

    #[test]
    fn every_frame_of_claudes_spinner_is_work_and_a_dotted_answer_is_not() {
        let state = |line: &str| classify(ProviderKind::Claude, line);
        for frame in ["·", "✢", "✳", "✶", "✻", "✽"] {
            for row in ["Waddling…", "Running the tests… (9s · ↓ 320 tokens)"] {
                assert_eq!(state(&format!("{frame} {row}")), ScreenState::Working);
            }
        }
        assert_eq!(state("· the first of two points"), ScreenState::Unknown);
    }

    #[test]
    fn codex_loads_its_history_while_that_stands_above_its_input_line() {
        let codex = ProviderKind::Codex;
        let loading = "  >_ OpenAI Codex\n\n  Resuming session…\n\n› Ask Codex to do anything";
        let typed = loading.replace("Ask Codex to do anything", "my words\n  go on");
        assert!(is_resuming(codex, loading));
        assert!(is_resuming(codex, &format!("{typed}\n\n  ? for shortcuts")));
        let quoted = loading.replace("…\n", "…\n• That row means that it loads.\n");
        for loaded in [&quoted, "› Ask Codex to do anything", "  Resuming session…"] {
            assert!(!is_resuming(codex, loaded), "{loaded}");
        }
        assert!(!is_resuming(ProviderKind::Claude, loading));
    }

    #[test]
    fn codex_is_judged_by_the_rows_above_its_input_line() {
        let idle = include_str!(
            "../../../tests/fixtures/provider_blocks/codex/quota-real-dated-screen.txt"
        );
        let composer = "› Ask Codex to do anything";
        let status = "• Working (1m 41s • esc to interrupt)\n  └ Tip: Use /init.";
        let works = idle.replace(composer, &format!("{status}\n\n\n{composer}"));
        let typed = idle.replace(composer, "› my own words");
        for (screen, state) in [
            (idle, ScreenState::Ready),
            (&works, ScreenState::Working),
            (&typed, ScreenState::Unknown),
        ] {
            assert_eq!(classify(ProviderKind::Codex, screen), state, "{screen}");
        }
    }

    #[test]
    fn completed_claude_message_marker_does_not_hide_ready_prompt() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(tracker.observe(ProviderKind::Claude, "⏺ Done\n❯", false, false));
    }

    #[test]
    fn ordinary_completed_answer_words_do_not_hide_ready_prompt() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(tracker.observe(
            ProviderKind::Claude,
            "I finished writing the file\n❯",
            false,
            false
        ));
    }

    #[test]
    fn claude_tool_use_text_still_counts_as_work() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "⏺ Tool use\n❯", false, false));
        assert!(tracker.observe(ProviderKind::Claude, "❯", false, false));
    }

    #[test]
    fn one_reminder_per_ready_state_and_work_rearms_it() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Codex, "• Working", false, false));
        assert!(tracker.observe(ProviderKind::Codex, "›", false, false));
        assert!(!tracker.observe(ProviderKind::Codex, "›", false, false));
        assert!(!tracker.observe(ProviderKind::Codex, "◦ Running", false, false));
        assert!(tracker.observe(ProviderKind::Codex, "›", false, false));
    }

    fn claude_screen(name: &str) -> String {
        let path = format!("tests/fixtures/provider_blocks/claude/{name}-screen.txt");
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_real_claude_screen_tells_work_from_waiting() {
        let working = claude_screen("none-real-working");
        let idle = working.replace(" · esc to interrupt", "");
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, &idle, false, false));
        assert!(!tracker.observe(ProviderKind::Claude, &working, false, false));
        assert!(tracker.observe(ProviderKind::Claude, &idle, false, false));
        let server = claude_screen("unavailable-real-server-429");
        assert_eq!(classify(ProviderKind::Claude, &server), ScreenState::Ready);
        // The user has begun to type.
        let typed = idle
            .replace("\n❯\u{a0}\n", "\n❯ wait\n")
            .replace("\n❯\n", "\n❯ wait\n");
        assert_ne!(typed, idle);
        assert_eq!(classify(ProviderKind::Claude, &typed), ScreenState::Unknown);
    }

    #[test]
    fn an_agent_is_not_reminded_without_end() {
        let mut tracker = Tracker::default();
        for turn in 0..MOST_REMINDERS + 2 {
            assert!(!tracker.observe(ProviderKind::Codex, "• Working", false, false));
            let reminded = tracker.observe(ProviderKind::Codex, "›", false, false);
            assert_eq!(reminded, turn < MOST_REMINDERS);
        }
    }

    #[test]
    fn a_reminder_put_off_comes_later_and_does_not_count() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Codex, "• Working", false, false));
        for _ in 0..MOST_REMINDERS + 1 {
            assert!(tracker.observe(ProviderKind::Codex, "›", false, false));
            tracker.remind_later();
            assert!(!tracker.observe(ProviderKind::Codex, "›", false, false));
            tracker.not_before = Some(Instant::now());
        }
        assert!(tracker.observe(ProviderKind::Codex, "›", false, false));
    }

    #[test]
    fn pause_suppresses_reminders_until_resumed() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "❯", false, true));
        assert!(tracker.observe(ProviderKind::Claude, "❯", false, false));
    }

    #[test]
    fn approval_dialog_suppresses_a_ready_reminder_without_consuming_it() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(ProviderKind::Claude, "✻ Thinking", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "❯", true, false));
        assert!(tracker.observe(ProviderKind::Claude, "❯", false, false));
        assert!(!tracker.observe(ProviderKind::Claude, "❯", false, false));
    }
}
