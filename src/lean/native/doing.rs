//! What a working agent is busy with right now, read from the tool line its
//! CLI shows last. It only illustrates the agent in the TUI: nothing is stored
//! and no decision depends on it, so an unknown screen is simply no answer.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Doing {
    Thinking,
    Reading,
    Searching,
    Editing,
    Running,
    Browsing,
    Planning,
    Talking,
}

/// Bullets the CLIs put before a tool call or a message.
const BULLETS: &[char] = &[
    '⏺', '●', '•', '◦', '✓', '✔', '⊷', '→', '←', '✱', '✦', '%', '~', '*',
];
/// Marks of a line that belongs to the call above it.
const NESTED: &[char] = &['└', '⎿', '├'];

/// When the screen of an agent last showed something new. A CLI keeps a clock
/// and a spinner moving while nothing comes, so those do not count.
#[derive(Debug, Default)]
pub(super) struct Pulse {
    seen: Option<(u64, i64)>,
}

impl Pulse {
    /// Looks at `screen` and returns since when it has been the same. What
    /// changed while nobody looked counts as new just now.
    pub(super) fn feel(&mut self, screen: &str, now_ms: i64) -> i64 {
        let trace = trace(screen);
        match self.seen {
            Some((known, since)) if known == trace => since,
            _ => {
                self.seen = Some((trace, now_ms));
                now_ms
            }
        }
    }
}

/// The words of `screen` without how long something already takes. What a CLI
/// entertains the user with beside the way to cancel is no news either.
fn trace(screen: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    let lines = screen.lines().filter(|line| !line.contains("to cancel"));
    for word in lines.flat_map(str::split_whitespace) {
        let word = word.trim_matches(|ch: char| !ch.is_alphanumeric());
        if !word.is_empty() && !is_duration(word) {
            word.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// `12s`, `3m`, `1.5h`, `2m04s` or `03:12`.
fn is_duration(word: &str) -> bool {
    let unit = |ch: char| matches!(ch, 'h' | 'm' | 's' | ':');
    word.starts_with(|ch: char| ch.is_ascii_digit())
        && word.contains(unit)
        && word
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.' || unit(ch))
}

/// The activity shown by the last recognizable line of `screen`.
pub(super) fn detect(screen: &str) -> Option<Doing> {
    screen.lines().rev().find_map(line_activity)
}

fn line_activity(line: &str) -> Option<Doing> {
    let line = line.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '│' | '┃' | '|'));
    // The status row spins during every step and says nothing about it.
    if line.contains("to interrupt") || line.contains("esc interrupt") {
        return None;
    }
    let mark = line.chars().next()?;
    let text = line[mark.len_utf8()..].trim_start();
    if mark == '$' && !text.is_empty() {
        return Some(Doing::Running);
    }
    let nested = NESTED.contains(&mark);
    if text.is_empty() || !(nested || BULLETS.contains(&mark)) {
        return None;
    }
    match call(text) {
        Some(doing) => Some(doing),
        // Output of a call: the call itself is further up.
        None if nested => None,
        // A bullet without a tool is the agent talking its work through.
        None => Some(Doing::Thinking),
    }
}

/// The tool a line names, as the CLIs spell it: `Bash(cargo test)`,
/// `Ran cargo test`, `ReadFile src/main.rs`.
fn call(text: &str) -> Option<Doing> {
    let text = text.to_lowercase();
    if text.contains("(mcp)") {
        return Some(Doing::Talking);
    }
    let word = text
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()
        .unwrap_or_default();
    Some(match word {
        "read" | "reading" | "readfile" | "readmanyfiles" | "readfolder" | "view" | "viewed"
        | "explored" | "exploring" | "list" | "listed" | "listing" | "ls" => Doing::Reading,
        "search" | "searching" | "searchtext" | "grep" | "glob" | "find" | "findfiles" => {
            Doing::Searching
        }
        "searched" if text.contains("web") => Doing::Browsing,
        "searched" => Doing::Searching,
        "edit" | "edited" | "editing" | "multiedit" | "update" | "write" | "writing" | "wrote"
        | "writefile" | "create" | "created" | "added" | "deleted" | "patch" | "apply_patch"
        | "notebookedit" => Doing::Editing,
        "updated" if text.starts_with("updated plan") => Doing::Planning,
        "updated" => Doing::Editing,
        "bash" | "ran" | "run" | "running" | "shell" | "exec" | "command" => Doing::Running,
        "web" | "webfetch" | "websearch" | "fetch" | "fetching" | "googlesearch" => Doing::Browsing,
        "todowrite" | "todo" | "todos" | "writetodos" => Doing::Planning,
        "task" | "agent" | "called" | "calling" => Doing::Talking,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_tool_line_names_the_activity_in_every_cli() {
        for (screen, expected) in [
            ("⏺ Read(src/lib.rs)\n  ⎿  Read 40 lines", Doing::Reading),
            (
                "⏺ Read(src/lib.rs)\n⏺ Bash(cargo test)\n  ⎿  test result: ok\n✻ Pondering… (12s · esc to interrupt)",
                Doing::Running,
            ),
            ("⏺ Update(src/lib.rs)\n  ⎿  Added 3 lines", Doing::Editing),
            ("⏺ Web Search(\"ratatui\")", Doing::Browsing),
            ("⏺ antislop - submit_plan (MCP)(tasks: …)", Doing::Talking),
            ("⏺ I will look at the tests next.", Doing::Thinking),
            (
                "• Explored\n  └ Search office in src\n• Working (4s • esc to interrupt)",
                Doing::Searching,
            ),
            ("• Edited src/lib.rs (+3 -1)", Doing::Editing),
            ("• Updated Plan\n  └ □ Write tests", Doing::Planning),
            ("│ ✓  ReadFile src/main.rs │", Doing::Reading),
            ("┃  $ cargo test", Doing::Running),
        ] {
            assert_eq!(detect(screen), Some(expected), "{screen}");
        }
    }

    #[test]
    fn only_what_is_new_on_the_screen_is_a_sign_of_life() {
        let mut pulse = Pulse::default();
        let mut feel = |screen: &str, now| pulse.feel(screen, now);
        let start = "⏺ Bash(cargo test)\n  ⎿  Running… (3s)\n✻ Pondering… (12s · ↓ 1.2k tokens · esc to interrupt)";
        assert_eq!(feel(start, 1_000), 1_000);
        // The clock and the spinner go on, nothing else does.
        let later = "⏺ Bash(cargo test)\n  ⎿  Running… (14m 3s)\n✶ Pondering… (14m 12s · ↓ 1.2k tokens · esc to interrupt)";
        assert_eq!(feel(later, 900_000), 1_000);
        // The model writes: that is life, although no line is new.
        assert_eq!(feel(&later.replace("1.2k", "1.3k"), 901_000), 901_000);
        // A joke beside the way to cancel is not.
        let joke = |text: &str| format!("✦ Reading\n⠏ {text} (esc to cancel, 03:12)");
        assert_eq!(feel(&joke("Counting electrons…"), 902_000), 902_000);
        assert_eq!(feel(&joke("Herding cats…"), 999_000), 902_000);
    }

    #[test]
    fn prompts_and_plain_output_are_no_activity() {
        for screen in [
            "",
            "❯",
            "› Improve documentation",
            "warning: unused\n  5 | x",
        ] {
            assert_eq!(detect(screen), None, "{screen}");
        }
    }
}
