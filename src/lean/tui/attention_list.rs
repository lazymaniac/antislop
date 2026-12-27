//! The modal list of everything that needs the user, opened with F9 or from
//! the header badge. It holds only a selection: the entries stay in the
//! attention queue, and closing the list settles none of them. What the queue
//! does not know is listed above them and can be read, but not opened.

use super::app::jump_guard::JumpGuard;
use super::attention::{
    AttentionKey, AttentionProblem, AttentionQueue, AttentionRecord, ProblemKey,
};
use super::input_owner::{InputKind, InputOwner};
use super::workspace::name_of;
use super::*;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::Margin;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq)]
enum RowKey {
    Problem(ProblemKey),
    Entry(AttentionKey),
}

enum Row {
    Problem(AttentionProblem),
    Entry(Box<AttentionRecord>),
}

impl Row {
    fn key(&self) -> RowKey {
        match self {
            Self::Problem(problem) => RowKey::Problem(problem.key.clone()),
            Self::Entry(record) => RowKey::Entry(record.key.clone()),
        }
    }
}

/// Every row of the list: the problems, then the entries.
fn rows(queue: &AttentionQueue) -> Vec<Row> {
    let problems = queue.problems().into_iter().map(Row::Problem);
    let entries = queue.records().into_iter().map(Box::new).map(Row::Entry);
    problems.chain(entries).collect()
}

fn problem_count(rows: &[Row]) -> usize {
    rows.iter()
        .take_while(|row| matches!(row, Row::Problem(_)))
        .count()
}

/// Joins the parts within `width`, cutting the longest ones first, so that a
/// long name cannot push the error off its row.
fn join_within(parts: &[String], separator: &str, width: usize, theme: &Theme) -> String {
    let mut shortest_first: Vec<usize> = (0..parts.len()).collect();
    shortest_first.sort_by_key(|&index| parts[index].width());
    let mut room = width.saturating_sub(separator.width() * parts.len().saturating_sub(1));
    let mut cut = vec![String::new(); parts.len()];
    for (taken, &index) in shortest_first.iter().enumerate() {
        let share = parts[index].width().min(room / (parts.len() - taken));
        cut[index] = theme.fit(&parts[index], share);
        room -= share;
    }
    cut.join(separator)
}

#[derive(Default)]
pub(super) struct AttentionList {
    selected: Option<RowKey>,
    /// Where the selection was, so its neighbour follows when it resolves.
    index: usize,
    /// How many problem rows there were then; they are all above the entries.
    problems: usize,
    reason_scroll: usize,
    reason_page: usize,
    /// Rows of the last frame, all inside the viewport.
    hits: Vec<(Rect, RowKey)>,
}

impl AttentionList {
    pub(super) fn clear_hits(&mut self) {
        self.hits.clear();
    }

    fn select(&mut self, rows: &[Row], index: usize) {
        self.index = index.min(rows.len().saturating_sub(1));
        self.problems = problem_count(rows);
        let key = rows.get(self.index).map(Row::key);
        if key != self.selected {
            self.selected = key;
            self.reason_scroll = 0;
        }
    }

    /// Follows the selected row through a refresh. Once it is gone, the row
    /// that took its place is selected, or the last one; an entry keeps its
    /// place among the entries. A new list starts at the first entry.
    fn sync(&mut self, rows: &[Row]) {
        let problems = problem_count(rows);
        let index = rows
            .iter()
            .position(|row| Some(row.key()) == self.selected)
            .unwrap_or_else(|| match self.selected {
                None if problems < rows.len() => problems,
                Some(RowKey::Entry(_)) => self.index.saturating_sub(self.problems) + problems,
                _ => self.index,
            });
        self.select(rows, index);
    }

    fn draw(&mut self, frame: &mut Frame, queue: &AttentionQueue, theme: &Theme) {
        let rows = rows(queue);
        self.sync(&rows);
        self.hits.clear();
        let area = panel_area(frame.area(), 100);
        frame.render_widget(Clear, area);
        frame.render_widget(Block::default().style(theme.card()), area);
        let inner = if area.width >= 40 && area.height >= 10 {
            area.inner(Margin::new(2, 1))
        } else {
            area
        };
        let width = usize::from(inner.width);
        let row = |y: u16| Rect::new(inner.x, inner.y + y, inner.width, 1);
        let verbatim = |frame: &mut Frame, y: u16, text: &str, style: Style| {
            let text = theme.fit(text, width);
            frame.render_widget(Paragraph::new(text).style(style), row(y));
        };
        let line = |frame: &mut Frame, y: u16, text: &str, style: Style| {
            verbatim(frame, y, &theme.chrome(text), style);
        };
        let wide = width >= 24;
        let title = if wide { "Attention" } else { "Attn" };
        line(
            frame,
            0,
            &format!("{title}: {}", queue.mark(wide)),
            theme.title(),
        );
        let content = inner.height.saturating_sub(2);
        let Some(current) = rows.get(self.index) else {
            for (y, text) in (1..=content).zip(wrap("No sessions need attention", width)) {
                line(frame, y, &text, theme.dim());
            }
            line(
                frame,
                inner.height.saturating_sub(1),
                "Esc close",
                theme.dim(),
            );
            return;
        };

        let shown = (rows.len().min(usize::from(content)) as u16).min((content / 2).max(1));
        let first = self
            .index
            .saturating_sub(usize::from(shown).saturating_sub(1));
        for (y, (index, item)) in (1..=shown).zip(rows.iter().enumerate().skip(first)) {
            let picked = index == self.index;
            let marker = if picked { theme.glyphs().pointer } else { " " };
            let style = |unpicked| if picked { theme.selected() } else { unpicked };
            match item {
                Row::Problem(problem) => {
                    let error = problem.error.as_deref().unwrap_or("awaiting first reply");
                    let project = name_of(&problem.project);
                    let parts: Vec<_> = [
                        Some(project.as_str()),
                        problem.session.as_deref(),
                        Some(error),
                    ]
                    .into_iter()
                    .flatten()
                    .map(view::clean_line)
                    .collect();
                    let separator = theme.chrome(if wide { " · " } else { " " });
                    let text = join_within(&parts, &separator, width.saturating_sub(2), theme);
                    verbatim(
                        frame,
                        y,
                        &format!("{marker} {text}"),
                        style(theme.warning()),
                    );
                }
                Row::Entry(record) => {
                    let stale = if record.stale { " (stale)" } else { "" };
                    let text = format!(
                        "{marker} {}{stale} {}",
                        record.item.status.replace('_', " "),
                        view::clean_line(&format!("{} · {}", record.item.title, record.item.label))
                    );
                    line(frame, y, &text, style(theme.text()));
                }
            }
            self.hits.push((row(y), item.key()));
        }

        let mut top = 1 + shown;
        if content >= shown + 4 {
            let place = match current {
                Row::Problem(problem) => [Some(name_of(&problem.project)), problem.session.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                Row::Entry(record) => format!(
                    "{} · {} · {}",
                    name_of(&record.owner),
                    record.item.label,
                    record.item.identity
                ),
            };
            line(frame, top + 1, &view::clean_line(&place), theme.dim());
            top += 2;
        }
        let (text, style) = match current {
            Row::Problem(problem) => match problem.error.as_deref() {
                Some(error) => (error, theme.error()),
                None => ("Awaiting the first reply.", theme.warning()),
            },
            Row::Entry(record) => (
                [record.item.reason.as_deref(), Some(&record.item.title)]
                    .into_iter()
                    .flatten()
                    .find(|text| !text.trim().is_empty())
                    .unwrap_or("no reason was recorded"),
                theme.error(),
            ),
        };
        let reason = wrap(&theme.clean(&view::clean(text)), width);
        self.reason_page = usize::from((inner.height - 1).saturating_sub(top));
        self.reason_scroll = self
            .reason_scroll
            .min(reason.len().saturating_sub(self.reason_page));
        for (y, text) in (top..inner.height - 1).zip(reason.iter().skip(self.reason_scroll)) {
            verbatim(frame, y, text, style);
        }
        let position = format!(
            "PgUp/PgDn reason {}/{}",
            self.reason_scroll + 1,
            reason.len()
        );
        let opens = matches!(current, Row::Entry(_));
        let hint = if !wide {
            if opens { "Enter Esc" } else { "Esc close" }.to_owned()
        } else {
            let mut parts = if reason.len() > self.reason_page {
                vec!["↑/↓", &position, "Esc close"]
            } else {
                vec!["↑/↓ select", "Esc close"]
            };
            if opens {
                parts.insert(0, "Enter open");
            }
            view::fit_hint(&parts, width, true)
        };
        line(frame, inner.height - 1, &hint, theme.dim());
    }
}

impl App {
    pub(super) fn toggle_attention(&mut self) {
        if self.attention_list.take().is_some() {
            return;
        }
        if self.native_focused() {
            self.notice = Some("Exit native terminal input (Ctrl+]) to open Attention.".into());
            return;
        }
        self.workbench_dragging = false;
        let mut list = AttentionList::default();
        list.sync(&rows(&self.attention));
        self.attention_list = Some(list);
    }

    /// Whether `key` asks for the list where it can open. F9 does so while the
    /// user writes too; its letter only where letters are commands.
    pub(super) fn opens_attention(&self, key: &KeyEvent) -> bool {
        (key.code == KeyCode::F(9)
            || names_attention(key) && self.mode() == input_owner::Mode::Navigation)
            && self.attention_reachable()
    }

    /// The list opens wherever no form, editor or other modal has the keys.
    pub(super) fn attention_reachable(&self) -> bool {
        matches!(
            self.input_owner(InputKind::Key),
            InputOwner::Navigation
                | InputOwner::Composer
                | InputOwner::Decision
                | InputOwner::Interview
                | InputOwner::Review
                | InputOwner::Plan
        )
    }

    /// The list owns every key while it is open, whether it uses it or not.
    pub(super) fn attention_key(&mut self, key: KeyEvent) {
        let rows = rows(&self.attention);
        let Some(list) = self.attention_list.as_mut() else {
            return;
        };
        list.sync(&rows);
        match key.code {
            KeyCode::Esc | KeyCode::F(9) => self.attention_list = None,
            KeyCode::Up => list.select(&rows, list.index.saturating_sub(1)),
            KeyCode::Down => list.select(&rows, list.index + 1),
            KeyCode::Home => list.select(&rows, 0),
            KeyCode::End => list.select(&rows, usize::MAX),
            KeyCode::PageUp => {
                list.reason_scroll = list.reason_scroll.saturating_sub(list.reason_page.max(1));
            }
            KeyCode::PageDown => list.reason_scroll += list.reason_page.max(1),
            KeyCode::Enter => {
                if let Some(RowKey::Entry(key)) = list.selected.clone() {
                    self.open_attention_entry(&key, JumpGuard::Enter);
                }
            }
            _ if names_attention(&key) => self.attention_list = None,
            _ => {}
        }
    }

    pub(super) fn attention_mouse(&mut self, mouse: MouseEvent) {
        let at = (mouse.column, mouse.row).into();
        match mouse.kind {
            MouseEventKind::ScrollUp => self.attention_key(KeyCode::Up.into()),
            MouseEventKind::ScrollDown => self.attention_key(KeyCode::Down.into()),
            MouseEventKind::Down(MouseButton::Left) => {
                if self
                    .brand_actions
                    .iter()
                    .any(|(area, command)| *command == Command::Attention && area.contains(at))
                {
                    self.attention_list = None;
                    return;
                }
                let hit = self
                    .attention_list
                    .as_ref()
                    .and_then(|list| list.hits.iter().find(|(area, _)| area.contains(at)))
                    .map(|(_, key)| key.clone());
                match hit {
                    Some(RowKey::Entry(key)) => {
                        self.open_attention_entry(&key, JumpGuard::Click(at));
                    }
                    Some(problem) => self.select_attention_row(&problem),
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// A clicked problem has nothing to open; its whole error is shown.
    fn select_attention_row(&mut self, key: &RowKey) {
        let rows = rows(&self.attention);
        if let Some(list) = self.attention_list.as_mut()
            && let Some(index) = rows.iter().position(|row| row.key() == *key)
        {
            list.select(&rows, index);
        }
    }

    /// A refused jump says why in the notice and leaves the list open.
    fn open_attention_entry(&mut self, key: &AttentionKey, opener: JumpGuard) {
        let list = self.attention_list.take();
        match self.jump_to_attention(key) {
            Ok(()) => self.jump_guard = Some(opener),
            Err(error) => {
                self.notice = Some(error);
                self.attention_list = list;
            }
        }
    }

    pub(super) fn draw_attention(&mut self, frame: &mut Frame, theme: &Theme) {
        if let Some(list) = self.attention_list.as_mut() {
            list.draw(frame, &self.attention, theme);
        }
    }
}

fn names_attention(key: &KeyEvent) -> bool {
    keymap::global(*key).is_some_and(|binding| binding.command == Command::Attention)
}

#[cfg(test)]
#[path = "tests/attention_list.rs"]
mod tests;
