mod review;

use super::super::keymap::{self, Keys};
use super::*;
use crate::lean::tui::{theme::Theme, visual_text_lines};
use ratatui::layout::Margin;
use std::{iter, mem};
use unicode_width::UnicodeWidthStr;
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
    Config,
    Review,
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
            Help::Config => surface(help_config(), &[]),
            Help::Review => review::lines(),
        }
    }

    fn global_lines(self) -> Vec<String> {
        let unavailable: &[char] = match self {
            Help::Chat | Help::Graph | Help::Details => &[],
            Help::Diff => &['/', 'y'],
            Help::Comment | Help::Plan | Help::History | Help::Config | Help::Review => {
                return Vec::new();
            }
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
                    "Ctrl+G           attention: what needs you, also while writing",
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
        let (width, margin) = help_width(area.width);
        let inner = usize::from(width - 2 * margin);
        let lines = self.lines_for_width(inner);
        let height = (lines.len() as u16 + 2).min(area.height).max(1);
        let visible_lines = usize::from(height.saturating_sub(2));
        lines.len().saturating_sub(visible_lines)
    }

    pub fn draw(self, frame: &mut Frame) {
        self.draw_scroll(frame, 0);
    }

    pub fn draw_scroll(self, frame: &mut Frame, scroll: usize) {
        self.draw_themed(frame, scroll, &Theme::from_env());
    }

    pub(in crate::lean::tui) fn draw_themed(self, frame: &mut Frame, scroll: usize, theme: &Theme) {
        let area = frame.area();
        if area.width == 0 || area.height == 0 {
            return;
        }
        let (width, margin) = help_width(area.width);
        let inner = usize::from(width - 2 * margin);
        let lines = self.lines_for_width(inner);
        draw_help_box(frame, area, (width, margin), (lines, scroll), theme);
    }
}

fn help_width(width: u16) -> (u16, u16) {
    if width >= 40 {
        ((width - 2).min(84), 1)
    } else {
        (width, 0)
    }
}

fn draw_help_box(
    frame: &mut Frame,
    area: Rect,
    (width, margin): (u16, u16),
    (lines, scroll): (Vec<String>, usize),
    theme: &Theme,
) {
    let height = (lines.len() as u16 + 2).min(area.height).max(1);
    let box_area = help_box_area(area, width, height);
    let visible = usize::from(height.saturating_sub(2));
    let max_scroll = lines.len().saturating_sub(visible);
    let shown = lines
        .iter()
        .skip(scroll.min(max_scroll))
        .take(visible)
        .map(|line| key_colored(theme.chrome(line), theme))
        .collect::<Vec<_>>();
    let title = help_title(width, max_scroll > 0);
    theme.dialog(frame, box_area);
    let heading = if theme.office_cards() {
        theme.card_header()
    } else {
        theme.title()
    };
    frame.render_widget(
        Paragraph::new(theme.chrome(title)).style(heading),
        Rect::new(
            box_area.x + margin,
            box_area.y,
            box_area.width.saturating_sub(2 * margin),
            1,
        ),
    );
    frame.render_widget(
        Paragraph::new(shown).style(theme.text()),
        box_area.inner(Margin::new(margin, 1)),
    );
}

/// In the look of the office the keys stand out from what they do, and a line
/// that names no key is a heading.
fn key_colored(line: String, theme: &Theme) -> Line<'static> {
    if !theme.office_cards() {
        return Line::raw(line);
    }
    // A narrow box has a colon there instead of a column.
    let key = |mark: &str, longest| line.find(mark).filter(|end| (1..=longest).contains(end));
    let Some(end) = key("  ", 40).or_else(|| key(": ", 18)) else {
        let style = if line.starts_with(' ') {
            theme.text()
        } else {
            theme.title().add_modifier(Modifier::BOLD)
        };
        return Line::styled(line, style);
    };
    let (key, rest) = line.split_at(end);
    Line::from(vec![
        Span::styled(key.to_owned(), theme.accent().add_modifier(Modifier::BOLD)),
        Span::raw(rest.to_owned()),
    ])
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
        (true, 12..) => "help ↑/↓ Esc",
        (false, 12..) => " help · Esc ",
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
    // Display width, not char count: CJK and other wide graphemes occupy
    // two columns, and truncation below is grapheme-aware via `truncate`.
    if compact.width() <= inner {
        return vec![compact];
    }
    wrap_hint(&compact, inner)
}

/// A wide box keeps keys in their column and wraps a long description
/// under its own start.
fn aligned_help_line(line: &str, inner: usize) -> Vec<String> {
    let column = line.find("  ").and_then(|gap| {
        line[gap..]
            .find(|ch: char| ch != ' ')
            .map(|desc| gap + desc)
    });
    let Some(column) = column.filter(|_| line.width() > inner) else {
        return vec![truncate(line, inner)];
    };
    let indent = line[..column].width();
    if indent + 12 > inner {
        return vec![truncate(line, inner)];
    }
    let mut out = Vec::new();
    let mut current = line[..column].to_string();
    for word in line[column..].split_whitespace() {
        let used = current.width();
        let words = used > indent;
        if words && used + 1 + word.width() > inner {
            out.push(mem::replace(&mut current, " ".repeat(indent)));
        } else if words {
            current.push(' ');
        }
        current.push_str(word);
    }
    out.push(current);
    out.into_iter().map(|row| truncate(&row, inner)).collect()
}

pub(in crate::lean::tui) fn wrap_hint(text: &str, width: usize) -> Vec<String> {
    let indent = if width >= 20 { "   " } else { "" };
    let room = width.saturating_sub(indent.len()).max(1);
    let mut rows = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let pieces = if word.width() > room {
            word.split_inclusive('/')
                .flat_map(|piece| visual_text_lines(piece, room))
                .collect()
        } else {
            vec![word.to_owned()]
        };
        for (index, piece) in pieces.iter().enumerate() {
            let blank = current.trim().is_empty();
            let gap = if blank || index > 0 { "" } else { " " };
            if !blank && current.width() + gap.len() + piece.width() > width {
                rows.push(mem::replace(&mut current, indent.to_owned()));
            } else {
                current.push_str(gap);
            }
            current.push_str(piece);
        }
    }
    rows.push(current);
    rows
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
        // composer is empty, which is the exception each of these lines carries.
        "Enter            send to the displayed recipient; if empty, confirm a waiting decision's choice",
        "Ctrl+Enter       send, where the terminal reports it",
        "Ctrl+V           attach an image from the system clipboard",
        "Alt+Backspace    remove the latest pending image",
        "@t2 text         message worker t2 (copied in chat)",
        "Alt+Enter, Ctrl+J  newline in draft",
        "↑/↓              line in draft; sent history at edges (a waiting decision moves its choice while nothing is written)",
        "PgUp/PgDn        scroll conversation (a decision with a body of its own pages that body)",
        // Named below the first page: Enter is the send the first page
        // teaches, and this one stays for terminals without Ctrl+Enter.
        "Ctrl+S           send, on every terminal",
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
        "right click      menu of the card under the pointer",
        ": follow, group  command palette: follow who works, or order the cards",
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
        "←/→              previous / next Workbench tab",
        "Shift+Up/Down    previous / next agent from any Workbench pane",
        "Tab              ↑/↓ move in the list of agents, or in the content again",
        ": split, zoom    command palette: split view, or one panel alone",
        "Alt+Up/Down      resize terminal in split view",
        "Alt+Left/Right   previous / next result document",
        "u                task recovery actions",
        "PTY: Ctrl+]      navigation; Shift+Up/Down agents; other keys go to CLI",
        "↑/↓ PgUp/PgDn    scroll conversation and other content",
        "Enter            fold / expand dashboard card (Overview)",
        "Esc              back to graph",
    ]
}

fn help_diff() -> &'static [&'static str] {
    &[
        "↑/↓ PgUp/PgDn    select line (or file)",
        "←/→              Workbench: previous / next tab; graph inspector: file",
        "Tab              Workbench: ↑/↓ move in the list of agents, or here again",
        "Ctrl+R           refresh",
        "Alt+Up/Down / P  resize split / keep its terminal while you browse",
        "t                focus and enter native PTY; Ctrl+] returns",
        "Esc              Workbench Summary / back from graph inspector",
    ]
}

fn help_plan() -> &'static [&'static str] {
    &[
        "↑/↓ PgUp/PgDn    move",
        "Home / End       top / bottom",
        "←/→, Tab, Enter  choose and press a button",
        "Ctrl+S           send your comments for review",
        "Shift+PgUp/PgDn  scroll the selected task (graph panel)",
        ":                command palette",
        "?                help",
        "Esc              close",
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

fn help_config() -> &'static [&'static str] {
    &[
        "Settings editor (C in navigation)",
        "Ctrl+S           save/apply: validate and apply the draft",
        "Ctrl+R           reload: discards a dirty draft on success; a failed reload keeps the draft and shows the raw error",
        "Esc              close; the draft is kept, also during a request",
        "Shift+←/→        previous / next section",
        "↑/↓, Tab         previous / next field",
        "Enter            cycle a choice",
        "Ctrl+N / Ctrl+D  add / delete provider, profile or route",
        "Ctrl+O           models: discover and pick one on a model field",
        "Ctrl+L           detail pages: Diagnostics, Source, Actions",
        "PgUp/PgDn, ↑/↓   scroll an open detail page; Esc back",
        "Add chooser      ↑/↓/Tab choose, Enter add, Esc cancel",
        "Model picker     ↑/↓ move, Enter pick, Esc cancel",
        "Fallback list    Enter opens it: a add, x/Del remove, u/d or Shift+↑/↓ move, ↑/↓ select, Enter apply, Esc cancel",
        "?                this help, from a detail page, a list or a chooser",
        "Reopen           refreshes; preserves a dirty draft",
        "Compact view (<40 columns or <9 rows)",
        "Second row       section position; ↑/↓ scrolls the field window",
        "Long errors      wrap below their field; Ctrl+L Diagnostics shows them in full",
        "Short of rows    ^L detail stays visible; its Actions page lists every key",
        "Every action works from the keyboard; pointer use is optional",
    ]
}
