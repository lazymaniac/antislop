use super::super::keymap::{self, Keys};
use super::*;
use std::iter;
/// Where the help was opened, for the keys it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Help {
    Chat,
    Graph,
    Details,
    Diff,
    Comment,
    Plan,
    History,
}

impl Help {
    fn lines(self) -> Vec<String> {
        match self {
            Help::Chat => surface(help_chat(), &[]),
            Help::Graph => surface(help_graph(), keymap::GRAPH),
            Help::Details => surface(help_details(), keymap::WORKBENCH),
            Help::Diff => surface(help_diff(), keymap::DIFF),
            Help::Comment => surface(help_comment(), &[]),
            Help::Plan => surface(help_plan(), keymap::PLAN),
            Help::History => surface(help_history(), keymap::HISTORY),
        }
    }

    fn global_lines(self) -> Vec<String> {
        let unavailable: &[char] = match self {
            Help::Chat | Help::Graph | Help::Details => &[],
            Help::Diff => &['/', 'y'],
            Help::Comment | Help::Plan | Help::History => return Vec::new(),
        };
        iter::once("Global keys (while not writing)".to_owned())
            .chain(
                keymap::GLOBAL
                    .iter()
                    .filter(|binding| !unavailable.contains(&binding.key))
                    .map(|binding| key_line(&keymap::name(binding.key), binding.label)),
            )
            .chain(
                [
                    "Ctrl+Y           copy selection while writing",
                    "Ctrl+C           quit frontend; daemon work continues",
                    "Editors keep their text-editing keys; Esc leaves the editor first",
                    "Native PTY: Ctrl+]      navigation; Shift+Up/Down agents; other keys go to CLI",
                ]
                .map(str::to_owned),
            )
            .collect()
    }

    pub fn lines_for_width(self, inner: usize) -> Vec<String> {
        self.lines()
            .into_iter()
            .chain(self.global_lines())
            .flat_map(|line| help_line(&line, inner))
            .collect()
    }

    pub fn max_scroll(self, area: Rect) -> usize {
        if area.width == 0 || area.height == 0 {
            return 0;
        }
        let width = if area.width >= 8 {
            area.width.saturating_sub(2).min(84)
        } else {
            area.width
        };
        let inner = usize::from(width.saturating_sub(2));
        let lines = self.lines_for_width(inner);
        let height = (lines.len() as u16 + 2).min(area.height).max(1);
        let visible_lines = usize::from(height.saturating_sub(2));
        lines.len().saturating_sub(visible_lines)
    }

    pub fn draw(self, frame: &mut Frame) {
        self.draw_scroll(frame, 0);
    }

    pub fn draw_scroll(self, frame: &mut Frame, scroll: usize) {
        let area = frame.area();
        if area.width == 0 || area.height == 0 {
            return;
        }
        let width = help_width(area.width);
        let inner = usize::from(width.saturating_sub(2));
        let lines = self.lines_for_width(inner);
        draw_help_box(frame, area, width, lines, scroll);
    }
}

fn help_width(width: u16) -> u16 {
    if width >= 8 {
        width.saturating_sub(2).min(84)
    } else {
        width
    }
}

fn draw_help_box(frame: &mut Frame, area: Rect, width: u16, lines: Vec<String>, scroll: usize) {
    let theme = crate::lean::tui::theme::Theme::from_env();
    let height = (lines.len() as u16 + 2).min(area.height).max(1);
    let box_area = help_box_area(area, width, height);
    let visible = usize::from(height.saturating_sub(2));
    let max_scroll = lines.len().saturating_sub(visible);
    let shown = lines
        .iter()
        .skip(scroll.min(max_scroll))
        .take(visible)
        .map(|line| Line::raw(theme.chrome(line)))
        .collect::<Vec<_>>();
    let title = help_title(width, max_scroll > 0);
    frame.render_widget(Clear, box_area);
    frame.render_widget(Block::default().style(theme.card()), box_area);
    frame.render_widget(
        Paragraph::new(theme.chrome(title)).style(theme.title()),
        Rect::new(
            box_area.x + 1,
            box_area.y,
            box_area.width.saturating_sub(2),
            1,
        ),
    );
    frame.render_widget(
        Paragraph::new(shown).style(theme.text()),
        box_area.inner(ratatui::layout::Margin::new(1, 1)),
    );
}

fn help_box_area(area: Rect, width: u16, height: u16) -> Rect {
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + area.height.saturating_sub(height) / 3,
        width,
        height,
    )
}

fn help_title(width: u16, scrolling: bool) -> &'static str {
    match (scrolling, width) {
        (true, 44..) => " help · ↑/↓ scroll · Esc closes ",
        (true, 26..) => " help · ↑/↓ · Esc ",
        (false, 36..) => " help · Esc closes ",
        (false, 14..) => " help · Esc ",
        _ => " help ",
    }
}

fn compact_help_line(line: &str) -> String {
    let mut parts = line.splitn(2, "  ");
    if let (Some(key), Some(desc)) = (parts.next(), parts.next()) {
        let key = key.trim();
        let desc = desc.trim();
        if !key.is_empty() && !desc.is_empty() {
            return format!("{key}: {desc}");
        }
    }
    line.to_string()
}

fn help_line(line: &str, inner: usize) -> Vec<String> {
    if inner >= 60 {
        return aligned_help_line(line, inner);
    }
    let compact = compact_help_line(line);
    if compact.chars().count() <= inner {
        return vec![compact];
    }
    if let Some((key, desc)) = compact.split_once(": ") {
        return wrap_help_description(key, desc, inner);
    }
    vec![truncate(&compact, inner)]
}

/// A wide box keeps keys in their column and wraps a long description
/// under its own start.
fn aligned_help_line(line: &str, inner: usize) -> Vec<String> {
    let column = line.find("  ").and_then(|gap| {
        line[gap..]
            .find(|ch: char| ch != ' ')
            .map(|desc| gap + desc)
    });
    let Some(column) = column.filter(|_| line.chars().count() > inner) else {
        return vec![truncate(line, inner)];
    };
    let indent = line[..column].chars().count();
    if indent + 12 > inner {
        return vec![truncate(line, inner)];
    }
    let mut out = Vec::new();
    let mut current = line[..column].to_string();
    for word in line[column..].split_whitespace() {
        let used = current.chars().count();
        let words = used > indent;
        if words && used + 1 + word.chars().count() > inner {
            out.push(std::mem::replace(&mut current, " ".repeat(indent)));
        } else if words {
            current.push(' ');
        }
        current.push_str(word);
    }
    out.push(current);
    out.into_iter().map(|row| truncate(&row, inner)).collect()
}

fn wrap_help_description(key: &str, desc: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = format!("{key}: ");
    for word in desc.split_whitespace() {
        append_help_word(&mut current, word, width, &mut out);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn append_help_word(current: &mut String, word: &str, width: usize, out: &mut Vec<String>) {
    let has_prefix = current.ends_with(": ") || current.ends_with("   ");
    let needed = word.chars().count() + usize::from(!has_prefix);
    if current.chars().count() + needed > width && current.chars().count() > 3 {
        out.push(std::mem::replace(current, format!("   {word}")));
    } else {
        if !has_prefix {
            current.push(' ');
        }
        current.push_str(word);
    }
}

fn key_line(key: &str, label: &str) -> String {
    format!("{key:<17}{label}")
}

fn surface(lines: &[&str], keys: Keys) -> Vec<String> {
    keys.iter()
        .map(|(key, label)| key_line(&keymap::name(*key), label))
        .chain(lines.iter().map(|line| (*line).to_owned()))
        .collect()
}

fn help_chat() -> &'static [&'static str] {
    &[
        // A decision that waits for an answer owns the keys below while the
        // composer is active, which is the exception each of these lines carries.
        "Enter            send to the displayed recipient, or confirm a waiting decision's highlighted choice",
        "Ctrl+Enter       send while a waiting decision holds Enter",
        "Ctrl+V           attach an image from the system clipboard",
        "Alt+Backspace    remove the latest pending image",
        "@t2 text         message worker t2 (copied in chat)",
        "Alt+Enter, Ctrl+J  newline in draft",
        "↑/↓              line in draft; sent history at edges (a waiting decision moves its choice while the draft is empty)",
        "PgUp/PgDn        scroll conversation (a decision with a body of its own pages that body)",
        // Named below the first page: the terminal that needs it is the one the
        // keybar already tells about, and the first page stays the composer's
        // own essentials.
        "Ctrl+S           that send where a terminal cannot tell Ctrl+Enter from Enter",
        "Ctrl+R           change recipient (including broadcast)",
        "Ctrl+T           queue / steer / interrupt the running turn",
        "Ctrl+A / Ctrl+E  line start / end",
        "Ctrl+U / Ctrl+K  editors: delete to start / end of line",
        "Ctrl+W           delete word left",
        "Planning starts after you confirm the scope",
        "/direct text     run the text as a 1-task plan (other actions: command palette)",
        "text             typed text is always sent as chat; keys act once you leave the composer",
        "Esc              close composer and retain draft",
    ]
}

fn help_graph() -> &'static [&'static str] {
    &[
        "arrows           select a work card",
        "Enter            open selected or remembered stage in Workbench",
        "Tab/Shift+Tab    select a stage in the inspector",
        "PgUp/PgDn, wheel scroll the graph (Shift+wheel sideways)",
        "Inspector wheel / Shift+PgUp/PgDn  scroll full messages",
        "Shift+Home/End   first / last message row in inspector",
    ]
}

fn help_details() -> &'static [&'static str] {
    &[
        "1–9              select a Workbench tab",
        "Left/Right, Shift+Left/Right  previous / next Workbench tab",
        "Shift+Up/Down    previous / next agent from any Workbench pane",
        "Tab/Shift+Tab    sidebar / content / terminal focus",
        "Alt+Up/Down      resize terminal in split view",
        "Alt+Left/Right   previous / next result document",
        "u                task recovery actions; 1–3 session completion actions",
        "PTY: Ctrl+]      navigation; Shift+Up/Down agents; other keys go to CLI",
        "↑/↓ PgUp/PgDn    scroll conversation and other content",
        "Enter            fold / expand dashboard card (Overview)",
        "Esc              back to graph",
    ]
}

fn help_diff() -> &'static [&'static str] {
    &[
        "↑/↓ PgUp/PgDn    select line (or file)",
        "←/→              previous / next file",
        "Workbench: Tab   sidebar / content / terminal (Shift+Tab reverses)",
        "Shift+Left/Right  previous / next Workbench tab",
        "b / z            Workbench list / zoom focused panel",
        "Alt+Up/Down / P  resize split / pin terminal owner",
        ", / .            Workbench round; . on newest follows live",
        "t                focus and enter native PTY; Ctrl+] returns",
        "Esc              Workbench Summary / back from graph inspector",
    ]
}

fn help_plan() -> &'static [&'static str] {
    &[
        "↑/↓ PgUp/PgDn    move",
        "Home / End       top / bottom",
        "←/→, Tab, Enter  choose and press a button",
        "Shift+PgUp/PgDn  scroll the selected task (graph panel)",
        ":                command palette",
        "?                help",
        "Esc, q           close",
    ]
}

fn help_history() -> &'static [&'static str] {
    &[
        "↑/↓ PgUp/PgDn    scroll the report, or select a task in the graph panel",
        "Home / End       top / bottom",
        "Shift+arrows     pan the graph panel",
        ":                command palette",
        "Esc              close",
    ]
}

fn help_comment() -> &'static [&'static str] {
    &[
        "Enter, Ctrl+S    send comment",
        "Alt+Enter, Ctrl+J  newline in comment",
        "↑/↓              line in comment",
        "←/→              character left / right",
        "Alt/Ctrl+←/→     word left / right",
        "Home/End         start / end of line",
        "Alt/Ctrl+Home/End  start / end of comment",
        "Ctrl+A / Ctrl+E  start / end of line",
        "Ctrl+U / Ctrl+K  editors: delete to start / end of line",
        "Ctrl+W, Alt+Backspace  delete word left",
        "Esc              cancel comment (chat draft stays)",
    ]
}
