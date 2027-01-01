//! Where a CLI's output ends on its screen: above the input box it draws, when
//! it draws one.

use super::SCREEN_LINES;
use crate::config::ProviderKind;
use crate::lean::native::blocks::{self, ProviderBlock};
use crate::lean::native::readiness::{self, ScreenState};
use crate::lean::native::stops;

pub(super) struct Judged {
    pub(super) output: String,
    pub(super) screen_end: String,
    pub(super) state: ScreenState,
}

impl Judged {
    pub(super) fn is_retrying(&self) -> bool {
        self.output.lines().any(readiness::is_retry_status)
    }
}

pub(super) fn judge(provider: ProviderKind, screen: &str) -> Judged {
    let lines: Vec<&str> = screen.lines().collect();
    let last_lines = |lines: &[&str]| lines[lines.len().saturating_sub(SCREEN_LINES)..].join("\n");
    let screen_end = last_lines(&lines);
    let Some(top) = input_box(provider, &lines) else {
        return Judged {
            state: readiness::classify(provider, &screen_end),
            output: screen_end.clone(),
            screen_end,
        };
    };
    let output = last_lines(&lines[..top]);
    let interruptible = shows(lines.iter().skip(top + 3), "esc to interrupt");
    let above = output.lines().next_back().unwrap_or_default();
    let state = if interruptible || readiness::classify(provider, above) == ScreenState::Working {
        ScreenState::Working
    } else {
        ScreenState::Ready
    };
    Judged {
        output,
        screen_end,
        state,
    }
}

fn shows<'a>(mut lines: impl Iterator<Item = &'a &'a str>, hint: &str) -> bool {
    lines.any(|line| line.to_ascii_lowercase().contains(hint))
}

/// The first line of the input box. Agy, Gemini and OpenCode count theirs only
/// while nothing on it or below it says they are working or retrying.
fn input_box(provider: ProviderKind, lines: &[&str]) -> Option<usize> {
    let not_cancellable = |top: &usize| !shows(lines[*top..].iter(), "esc to cancel");
    match provider {
        ProviderKind::Claude => ruled_box('❯', lines),
        ProviderKind::Codex => ruled_box('›', lines),
        ProviderKind::Agy => ruled_box('>', lines).filter(not_cancellable),
        ProviderKind::Gemini => gemini_box(lines).filter(not_cancellable),
        ProviderKind::Opencode => opencode_box(lines),
        ProviderKind::Pi => None,
    }
}

fn is_rule(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| c == '─')
}

/// A rule, the line with the prompt glyph and a rule. A dialog's numbered choice
/// is not a prompt.
fn ruled_box(glyph: char, lines: &[&str]) -> Option<usize> {
    let is_prompt = |line: &str| {
        line.strip_prefix(glyph).is_some_and(|text| {
            text.trim_start().split_once('.').is_none_or(|(number, _)| {
                number.is_empty() || !number.chars().all(|c| c.is_ascii_digit())
            })
        })
    };
    lines
        .windows(3)
        .rposition(|rows| is_rule(rows[0]) && is_prompt(rows[1]) && is_rule(rows[2]))
}

/// Gemini's status row, rule, mode row and empty prompt.
fn gemini_box(lines: &[&str]) -> Option<usize> {
    let prompt = lines.iter().rposition(|line| {
        line.trim_start().starts_with(['>', '*']) && line.contains("Type your message")
    })?;
    let rule = lines[..prompt].iter().rposition(|line| is_rule(line))?;
    let status = rule
        .checked_sub(1)
        .is_some_and(|row| lines[row].ends_with("? for shortcuts"));
    (prompt - rule <= 4).then(|| rule - usize::from(status))
}

/// OpenCode's bordered box and the edge below it. The footer under the edge
/// holds the interrupt hint or the retry line.
fn opencode_box(lines: &[&str]) -> Option<usize> {
    let edge = lines
        .iter()
        .rposition(|line| line.trim_start().starts_with("╹▀"))?;
    let footer = &lines[edge + 1..];
    if shows(footer.iter(), "esc interrupt") || shows(footer.iter(), "[retrying") {
        return None;
    }
    let above = lines[..edge]
        .iter()
        .rposition(|line| !line.trim_start().starts_with('┃'));
    Some(above.map_or(0, |row| row + 1))
}

/// The messages that end the screen's output, ignoring the empty input box, its
/// ready prompt and OpenCode's agent and model line below them.
pub(super) fn last_messages(provider: ProviderKind, screen: &str) -> Vec<String> {
    let mut lines: Vec<&str> = screen.lines().collect();
    drop_prompt_and_borders(provider, &mut lines);
    blocks::screen_blocks(provider, &lines.join("\n"))
        .filter(|(_, end)| end + 1 == lines.len())
        .map(|(block, _)| block.reason)
        .collect()
}

/// The limit message the CLI's output ends with. Claude prints several below each
/// other and not each gives the reset, so of those that stand together the last
/// one with a reset is taken, else the last. A message that ends the footer
/// below an input box comes after them. With `fresh`, the rows printed since the
/// prompt, a message that is not among them ends the group.
pub(super) fn closing_limit(
    provider: ProviderKind,
    judged: &Judged,
    now_ms: i64,
    fresh: Option<&str>,
) -> Option<ProviderBlock> {
    let printed = |row: &str| fresh.is_none_or(|rows| rows.lines().any(|new| new == row));
    let together: Vec<ProviderBlock> = [&judged.screen_end, &judged.output]
        .into_iter()
        .flat_map(|rows| {
            let mut lines: Vec<&str> = rows.lines().collect();
            drop_prompt_and_borders(provider, &mut lines);
            blocks::closing_quotas(provider, &lines.join("\n"), printed)
        })
        .collect();
    let timed = together.iter().position(|block| {
        block
            .clone()
            .with_reset_as_of(now_ms)
            .resets_at_ms
            .is_some()
    });
    together.into_iter().nth(timed.unwrap_or(0))
}

pub(super) fn without_limit_rows(provider: ProviderKind, screen: &str) -> String {
    let rows: Vec<&str> = screen
        .lines()
        .filter(|row| !stops::limit_showing(provider, row))
        .collect();
    rows.join("\n")
}

/// Whether the CLI waits for the answer to its limit menu: below the menu's row
/// it has drawn neither an input box nor an empty prompt. A row of an answer
/// that reads the same has one of them below it.
pub(super) fn limit_menu_open(provider: ProviderKind, screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    lines
        .iter()
        .rposition(|line| stops::live_status(provider, line).is_some())
        .is_some_and(|row| input_row(provider, &lines[row + 1..]).is_none())
}

/// The first row of the input box, or the last empty prompt without a box.
fn input_row(provider: ProviderKind, rows: &[&str]) -> Option<usize> {
    let prompt = |row: &&str| readiness::is_composer(provider, row);
    input_box(provider, rows).or_else(|| rows.iter().rposition(prompt))
}

/// `screen` without the rows of a login screen or dialog that the CLI only
/// printed, such as those of a file its agent reads. At one of its own the CLI
/// waits for the user.
pub(in crate::lean::native::session) fn without_printed_dialogs(
    provider: ProviderKind,
    screen: &str,
) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    let printed =
        |row: usize| stops::asks_user(provider, lines[row]) && is_printed(provider, &lines[row..]);
    let own = (0..lines.len()).filter(|row| !printed(*row));
    own.map(|row| lines[row]).collect::<Vec<_>>().join("\n")
}

/// Whether the CLI went on below the first of `rows`: it printed a message or the
/// output of a tool, works, or takes input though that row does not end its output.
fn is_printed(provider: ProviderKind, rows: &[&str]) -> bool {
    let Some((row, below)) = rows.split_first() else {
        return false;
    };
    let marked = |row: &&str| row.trim_start().starts_with(['⏺', '⎿']);
    let works = judge(provider, &below.join("\n")).state == ScreenState::Working
        || ["esc to interrupt", "esc interrupt"]
            .iter()
            .any(|hint| shows(below.iter(), hint));
    below.iter().any(marked)
        || works
        || input_row(provider, below).is_some_and(|input| !ends_output(row, &below[..input]))
}

/// Whether nothing was printed after the message that starts at `row`. Only
/// Codex marks its errors, so only there a next row is known to be its rest.
fn ends_output(row: &str, below: &[&str]) -> bool {
    let wrapped = match row.trim_start().starts_with('■') {
        true => below.iter().take_while(|row| !is_empty(row)).count(),
        false => 0,
    };
    below[wrapped..].iter().all(|row| is_empty(row))
}

/// The rows above the input box, or all of them without one, up to the last
/// that is not an empty prompt or a border.
pub(super) fn above_input_box(provider: ProviderKind, rows: &str) -> String {
    let mut lines: Vec<&str> = rows.lines().collect();
    if let Some(top) = input_box(provider, &lines) {
        lines.truncate(top);
    }
    drop_prompt_and_borders(provider, &mut lines);
    lines.join("\n")
}

pub(super) fn server_text_at_end(provider: ProviderKind, rows: &str) -> Option<String> {
    let output = above_input_box(provider, rows);
    blocks::rejected_request(provider, &output)
        .filter(|(_, end)| end + 1 == output.lines().count())
        .map(|(block, _)| block.reason)
}

/// Whether the row holds nothing but blanks and borders.
fn is_empty(row: &str) -> bool {
    row.chars()
        .all(|c| c.is_whitespace() || ('\u{2500}'..='\u{257f}').contains(&c))
}

fn drop_prompt_and_borders(provider: ProviderKind, lines: &mut Vec<&str>) {
    while lines.last().is_some_and(|line| {
        is_empty(line)
            || readiness::is_ready_prompt(provider, line)
            || provider == ProviderKind::Opencode && line.trim_start().starts_with('▣')
    }) {
        lines.pop();
    }
}
