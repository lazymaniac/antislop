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
