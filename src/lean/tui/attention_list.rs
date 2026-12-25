//! The modal list of everything that needs the user, opened with F9 or from
//! the header badge. It holds only a selection: the entries stay in the
//! attention queue, and closing the list settles none of them.

use super::attention::{AttentionKey, AttentionRecord};
use super::input_owner::{InputKind, InputOwner};
use super::*;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::Margin;

#[derive(Default)]
pub(super) struct AttentionList {
    selected: Option<AttentionKey>,
    /// Where the selection was, so its neighbour follows when it resolves.
    index: usize,
    reason_scroll: usize,
    reason_page: usize,
    /// Rows of the last frame, all inside the viewport.
    hits: Vec<(Rect, AttentionKey)>,
}

impl AttentionList {
    pub(super) fn clear_hits(&mut self) {
        self.hits.clear();
    }

    fn select(&mut self, records: &[AttentionRecord], index: usize) {
        self.index = index.min(records.len().saturating_sub(1));
        let key = records.get(self.index).map(|record| record.key.clone());
        if key != self.selected {
            self.selected = key;
            self.reason_scroll = 0;
        }
    }

    /// Follows the selected entry through a refresh. Once it is gone, the
    /// entry that took its place is selected, or the last one.
    fn sync(&mut self, records: &[AttentionRecord]) {
        let index = records
            .iter()
            .position(|record| Some(&record.key) == self.selected.as_ref())
            .unwrap_or(self.index);
        self.select(records, index);
    }

    fn draw(&mut self, frame: &mut Frame, records: &[AttentionRecord], theme: &Theme) {
        self.sync(records);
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
        let line = |frame: &mut Frame, y: u16, text: &str, style: Style| {
            let text = theme.fit(&theme.chrome(text), width);
            frame.render_widget(Paragraph::new(text).style(style), row(y));
        };
        let title = if width >= 24 { "Attention" } else { "Attn" };
        line(
            frame,
            0,
            &format!("{title}: {}", records.len()),
            theme.title(),
        );
        let content = inner.height.saturating_sub(2);
        let Some(current) = records.get(self.index) else {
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

        let rows = (records.len().min(usize::from(content)) as u16).min((content / 2).max(1));
        let first = self
            .index
            .saturating_sub(usize::from(rows).saturating_sub(1));
        for (y, (index, record)) in (1..=rows).zip(records.iter().enumerate().skip(first)) {
            let picked = index == self.index;
            let marker = if picked { theme.glyphs().pointer } else { " " };
            let stale = if record.stale { " (stale)" } else { "" };
            let text = format!(
                "{marker} {}{stale} {}",
                record.item.status.replace('_', " "),
                view::clean_line(&format!("{} · {}", record.item.title, record.item.label))
            );
            let style = if picked {
                theme.selected()
            } else {
                theme.text()
            };
            line(frame, y, &text, style);
            self.hits.push((row(y), record.key.clone()));
        }

        let mut top = 1 + rows;
        if content >= rows + 4 {
            let project = record_project(current);
            let place = format!(
                "{project} · {} · {}",
                current.item.label, current.item.identity
            );
            line(frame, top + 1, &view::clean_line(&place), theme.dim());
            top += 2;
        }
        let text = [current.item.reason.as_deref(), Some(&current.item.title)]
            .into_iter()
            .flatten()
            .find(|text| !text.trim().is_empty())
            .unwrap_or("no reason was recorded");
        let reason = wrap(&theme.clean(&view::clean(text)), width);
        self.reason_page = usize::from((inner.height - 1).saturating_sub(top));
        self.reason_scroll = self
            .reason_scroll
            .min(reason.len().saturating_sub(self.reason_page));
        for (y, text) in (top..inner.height - 1).zip(reason.iter().skip(self.reason_scroll)) {
            frame.render_widget(
                Paragraph::new(theme.fit(text, width)).style(theme.error()),
                row(y),
            );
        }
        let position = format!(
            "PgUp/PgDn reason {}/{}",
            self.reason_scroll + 1,
            reason.len()
        );
        let hint = if width < 24 {
            "Enter Esc".to_owned()
        } else if reason.len() > self.reason_page {
            view::fit_hint(&["Enter open", "↑/↓", &position, "Esc close"], width, true)
        } else {
            view::fit_hint(&["Enter open", "↑/↓ select", "Esc close"], width, true)
        };
        line(frame, inner.height - 1, &hint, theme.dim());
    }
}

fn record_project(record: &AttentionRecord) -> String {
    record.owner.file_name().map_or_else(
        || record.owner.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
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
        list.sync(&self.attention.records());
        self.attention_list = Some(list);
    }

    /// F9 opens the list wherever no form, editor or other modal has the keys.
    pub(super) fn attention_reachable(&self) -> bool {
        matches!(
            self.input_owner(InputKind::Key),
            InputOwner::Navigation
                | InputOwner::Composer
                | InputOwner::Decision
                | InputOwner::Interview
                | InputOwner::Plan
        )
    }

    /// The list owns every key while it is open, whether it uses it or not.
    pub(super) fn attention_key(&mut self, key: KeyEvent) {
        let records = self.attention.records();
        let Some(list) = self.attention_list.as_mut() else {
            return;
        };
        list.sync(&records);
        match key.code {
            KeyCode::Esc | KeyCode::F(9) => self.attention_list = None,
            KeyCode::Up => list.select(&records, list.index.saturating_sub(1)),
            KeyCode::Down => list.select(&records, list.index + 1),
            KeyCode::Home => list.select(&records, 0),
            KeyCode::End => list.select(&records, usize::MAX),
            KeyCode::PageUp => {
                list.reason_scroll = list.reason_scroll.saturating_sub(list.reason_page.max(1));
            }
            KeyCode::PageDown => list.reason_scroll += list.reason_page.max(1),
            KeyCode::Enter => {
                if let Some(key) = list.selected.clone() {
                    self.open_attention_entry(&key);
                }
            }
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
                if let Some(key) = hit {
                    self.open_attention_entry(&key);
                }
            }
            _ => {}
        }
    }

    /// A refused jump says why in the notice and leaves the list open.
    fn open_attention_entry(&mut self, key: &AttentionKey) {
        let list = self.attention_list.take();
        if let Err(error) = self.jump_to_attention(key) {
            self.notice = Some(error);
            self.attention_list = list;
        }
    }

    pub(super) fn draw_attention(&mut self, frame: &mut Frame, theme: &Theme) {
        if let Some(list) = self.attention_list.as_mut() {
            list.draw(frame, &self.attention.records(), theme);
        }
    }
}

#[cfg(test)]
#[path = "tests/attention_list.rs"]
mod tests;
