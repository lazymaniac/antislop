use super::*;
use crate::lean::daemon::state_subdirectory;
use std::path::Path;

mod paste;

impl App {
    pub(super) fn enter_composer(&mut self) {
        self.release_question();
        self.unfocus_offer();
        if self.navigation.focus != NavigationFocus::Composer {
            self.navigation.composer_return =
                Some((self.navigation.focus, self.navigation.background_focus));
        }
        self.navigation.focus = NavigationFocus::Composer;
        self.navigation.background_focus = Focus::Chat;
    }

    pub(super) fn open_editor(&mut self, editor: Editor) {
        self.release_question();
        self.editor = Some(editor);
    }

    pub(super) fn open_comment_editor(&mut self, target: String) {
        let input = self.get_comment_draft(&target);
        self.open_editor(Editor {
            target,
            input,
            diff_anchor: None,
        });
    }

    pub(super) fn leave_composer(&mut self) {
        let fallback = if self.navigation.screen == Screen::Graph {
            (NavigationFocus::Graph, Focus::Graph)
        } else {
            (
                NavigationFocus::WorkbenchContent,
                self.navigation.background_focus,
            )
        };
        let (focus, background) = self.navigation.composer_return.take().unwrap_or(fallback);
        match focus {
            NavigationFocus::Graph
                if self.diff.is_none() && self.navigation.screen != Screen::Graph =>
            {
                self.close_workbench()
            }
            NavigationFocus::WorkbenchList
            | NavigationFocus::WorkbenchContent
            | NavigationFocus::WorkbenchTerminal
                if self.details.is_none() && self.navigation.screen == Screen::Graph =>
            {
                let key = match &self.navigation.target {
                    WorkbenchTarget::Session => "conversation".to_owned(),
                    WorkbenchTarget::Agent(key) => key.clone(),
                };
                self.open_details(key);
            }
            _ => {}
        }
        self.navigation.focus = focus;
        self.navigation.background_focus = background;
    }

    pub(super) fn start_composer(&mut self) -> bool {
        if self.plan_view.is_some()
            || self.editor.is_some()
            || self.flow_editor.is_some()
            || self.graph_filters.is_some()
            || self
                .details
                .as_ref()
                .is_some_and(|details| details.editing || details.searching)
        {
            return false;
        }
        if matches!(self.navigation.target, WorkbenchTarget::Agent(_))
            && self.navigation.screen == Screen::Workbench
            && self.details.is_some()
            && !self.prepare_message_editor()
        {
            return true;
        }
        if matches!(self.navigation.target, WorkbenchTarget::Agent(_))
            && self.navigation.screen == Screen::Workbench
            && let Some(details) = &mut self.details
        {
            if details.selected_round.is_some()
                && super::view::planning_specialist(&details.key).is_none()
            {
                self.notice = Some("Select the live round to send a message.".into());
                return true;
            }
            details.editing = true;
        }
        self.enter_composer();
        self.rearm_dismissed_decision();
        true
    }

    pub(super) fn rearm_dismissed_decision(&mut self) {
        if self.prompt_focus == decision_queue::PromptFocus::Dismissed {
            self.prompt_focus = if self.prompts_waiting() == 0 {
                decision_queue::PromptFocus::Idle
            } else {
                decision_queue::PromptFocus::Focused
            };
        }
    }

    pub fn comment_key(conversation: &str, plan: Option<&str>, target: &str) -> String {
        match plan {
            Some(p) => format!("{conversation}:{p}:{target}"),
            None => format!("{conversation}::{target}"),
        }
    }

    pub(super) fn comment_draft_key(
        conversation: &str,
        plan: Option<&str>,
        target: &str,
    ) -> String {
        let owner = view::planning_family(target).unwrap_or(target);
        Self::comment_key(conversation, plan, owner)
    }

    pub fn get_comment_draft(&mut self, target: &str) -> InputBuffer {
        self.restore_comment_draft(target).0
    }

    pub(super) fn restore_comment_draft(
        &mut self,
        target: &str,
    ) -> (InputBuffer, Option<DiffCommentAnchor>) {
        let key = Self::comment_draft_key(&self.conversation, self.view.plan.as_deref(), target);
        let fallback_key = Self::comment_draft_key(&self.conversation, None, target);
        self.take_comment_draft(&key)
            .or_else(|| self.take_comment_draft(&fallback_key))
            .unwrap_or_default()
    }

    pub(super) fn take_comment_draft(
        &mut self,
        key: &str,
    ) -> Option<(InputBuffer, Option<DiffCommentAnchor>)> {
        let text = self.comment_drafts.remove(key)?;
        let (cursor, preferred_col) = self
            .comment_draft_cursors
            .remove(key)
            .unwrap_or((text.len(), None));
        let anchor = self.comment_draft_anchors.remove(key);
        Some((restored_buffer(text, cursor, preferred_col), anchor))
    }

    pub fn save_comment_draft(&mut self, target: &str, input: InputBuffer) {
        self.save_comment_editor(Editor {
            target: target.to_owned(),
            input,
            diff_anchor: None,
        });
    }

    /// Where `editor` saves its text: under the plan it comments on.
    pub(super) fn draft_key(&self, editor: &Editor) -> String {
        let plan = editor
            .diff_anchor
            .as_ref()
            .map(|anchor| anchor.plan.as_str())
            .or(self.view.plan.as_deref());
        Self::comment_draft_key(&self.conversation, plan, &editor.target)
    }

    pub(super) fn save_comment_editor(&mut self, mut editor: Editor) {
        let key = self.draft_key(&editor);
        keep_stored_attempt_draft(self.comment_drafts.get(&key), &mut editor);
        self.comment_draft_cursors.insert(
            key.clone(),
            (editor.input.cursor, editor.input.preferred_col),
        );
        if let Some(anchor) = editor.diff_anchor {
            self.comment_draft_anchors.insert(key.clone(), anchor);
        } else {
            self.comment_draft_anchors.remove(&key);
        }
        self.comment_drafts.insert(key, editor.input.text);
    }

    pub(super) fn remove_sent_comment_draft(&mut self, sent: &Editor) {
        for plan in [self.view.plan.as_deref(), None] {
            let key = Self::comment_draft_key(&self.conversation, plan, &sent.target);
            if sent_draft_is_disposable(self.comment_drafts.get(&key), sent) {
                self.comment_drafts.remove(&key);
                self.comment_draft_cursors.remove(&key);
                self.comment_draft_anchors.remove(&key);
            }
        }
    }

    pub fn recall_history(&mut self, older: bool) {
        if self.history.is_empty() {
            return;
        }
        self.save_history_cursor();
        let Some(index) = self.history_target(older) else {
            return;
        };
        self.history_index = index;
        self.restore_history_input(index);
    }

    fn save_history_cursor(&mut self) {
        if let Some(curr) = self.history_index {
            self.history_item_cursors.insert(curr, self.input.cursor);
        }
    }

    fn history_target(&mut self, older: bool) -> Option<Option<usize>> {
        match (self.history_index, older) {
            (None, true) => {
                self.history_draft = self.input.text.clone();
                self.history_draft_cursor = self.input.cursor;
                self.history_draft_preferred_col = self.input.preferred_col;
                Some(Some(self.history.len() - 1))
            }
            (None, false) => None,
            (Some(i), true) => Some(Some(i.saturating_sub(1))),
            (Some(i), false) if i + 1 < self.history.len() => Some(Some(i + 1)),
            (Some(_), false) => Some(None),
        }
    }

    fn restore_history_input(&mut self, index: Option<usize>) {
        match index {
            Some(i) => {
                let text = self.history[i].clone();
                let saved_cursor = self.history_item_cursors.get(&i).copied();
                self.input = restored_buffer(text, saved_cursor.unwrap_or(usize::MAX), None);
            }
            None => {
                let text = std::mem::take(&mut self.history_draft);
                self.input = restored_buffer(
                    text,
                    self.history_draft_cursor,
                    self.history_draft_preferred_col,
                );
            }
        }
    }

    /// Restores the project's input history before a conversation is opened.
    pub fn load_history(&mut self, state: &std::path::Path) {
        let path = state.join("input-history.db");
        self.history = match history::load(&path) {
            Ok(entries) => entries,
            Err(error) => {
                self.notice = Some(format!(
                    "Cannot load input history ({}): {error}",
                    path.display()
                ));
                Vec::new()
            }
        };
        self.history_path = Some(path);
        self.load_places(state);
    }

    pub fn record_history(&mut self, text: &str) {
        self.history_index = None;
        self.history_draft.clear();
        self.history_draft_cursor = 0;
        self.history_draft_preferred_col = None;
        self.history_item_cursors.clear();
        let trimmed = text.trim();
        if !trimmed.is_empty() && self.history.last().map(String::as_str) != Some(trimmed) {
            self.history.push(trimmed.to_owned());
            if self.history.len() > history::LIMIT {
                self.history.remove(0);
            }
            if let Some(path) = &self.history_path
                && let Err(error) = history::append(path, trimmed)
            {
                self.notice = Some(format!(
                    "Cannot save input history ({}): {error}",
                    path.display()
                ));
            }
        }
    }

    pub(super) fn chat_key(&mut self, key: event::KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let super_key = key.modifiers.contains(KeyModifiers::SUPER);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('v') if control || super_key => self.paste_clipboard_image(),
            KeyCode::Backspace if alt => self.remove_last_image_attachment(),
            KeyCode::Esc => self.chat_escape(),
            KeyCode::Char('a') if control => self.input.move_home(),
            KeyCode::Char('s') if control => self.submit(),
            // What reaches this arm is a send, because the queue head takes the
            // key it claims before the composer route gets here: Ctrl+Enter
            // always, and a plain Enter when the head claims none, which
            // includes every composer holding text or an image. Alt+Enter is
            // left to `edit_key` below, which keeps the newline.
            KeyCode::Enter if !alt => self.submit(),
            KeyCode::End if alt || control => self.chat_buffer_end(),
            KeyCode::PageUp => self.scroll += 10,
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Up => self.chat_up(),
            KeyCode::Down => self.chat_down(),
            _ => self.input.edit_key(key),
        }
        true
    }

    fn remove_last_image_attachment(&mut self) {
        let active = self.active_conversation_key();
        if let Some(images) = self.image_drafts.get_mut(&active)
            && let Some(path) = images.pop()
        {
            self.notice = Some(format!(
                "Removed image {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }

    fn paste_clipboard_image(&mut self) {
        match super::clipboard::read_image() {
            Ok(bytes) => {
                let result = (|| -> crate::Result<std::path::PathBuf> {
                    let directory =
                        state_subdirectory(self.client.state_dir(), Path::new("clipboard-images"))?;
                    let path = directory.join(format!("{}.png", crate::id()));
                    std::fs::write(&path, bytes)?;
                    Ok(path)
                })();
                match result {
                    Ok(path) => self.add_image_attachment(path),
                    Err(error) => {
                        self.notice =
                            Some(format!("Clipboard image could not be retained: {error}"))
                    }
                }
            }
            Err(error) => self.notice = Some(error),
        }
    }

    pub(in crate::lean::tui) fn chat_escape(&mut self) {
        if self.history_index.is_some() {
            self.history_index = None;
            let text = std::mem::take(&mut self.history_draft);
            self.input = restored_buffer(
                text,
                self.history_draft_cursor,
                self.history_draft_preferred_col,
            );
        }
    }

    fn chat_buffer_end(&mut self) {
        self.input.move_buffer_end();
        self.scroll = 0;
    }

    fn chat_up(&mut self) {
        let width = self.input_width.max(1);
        if self.input.is_empty() {
            if self.history.is_empty() {
                self.scroll += 1;
            } else {
                self.recall_history(true);
            }
        } else if self.input.on_first_row(width) && !self.history.is_empty() {
            self.recall_history(true);
        } else if self.input.visual_cursor(width).1 > 0 {
            self.input.move_up(width);
        }
    }

    fn chat_down(&mut self) {
        let width = self.input_width.max(1);
        if self.history_index.is_some() && self.input.on_last_row(width) {
            self.recall_history(false);
        } else if self.input.is_empty() {
            self.scroll = self.scroll.saturating_sub(1);
        } else {
            self.chat_down_with_text(width);
        }
    }

    fn chat_down_with_text(&mut self, width: usize) {
        let (_, row) = self.input.visual_cursor(width);
        if row + 1 < self.input.visual_line_count(width) {
            self.input.move_down(width);
        } else if self.scroll > 0 {
            self.scroll = self.scroll.saturating_sub(1);
        }
    }

    pub(super) fn editor_key(&mut self, key: event::KeyEvent) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                if let Some(editor) = self.editor.take().filter(|e| !e.input.is_empty()) {
                    self.save_comment_editor(editor);
                }
            }
            KeyCode::Char('s') if control => self.submit_comment(),
            KeyCode::Enter if !alt => self.submit_comment(),
            KeyCode::Up => editor.input.move_up(self.editor_width.max(1)),
            KeyCode::Down => editor.input.move_down(self.editor_width.max(1)),
            _ => editor.input.edit_key(key),
        }
    }
}

pub(super) fn sent_draft_is_disposable(stored: Option<&String>, sent: &Editor) -> bool {
    view::planning_family(&sent.target).is_none() || stored == Some(&sent.input.text)
}

pub(super) fn keep_stored_attempt_draft(stored: Option<&String>, editor: &mut Editor) {
    let Some(stored) = stored.filter(|stored| {
        view::planning_family(&editor.target).is_some()
            && !stored.is_empty()
            && **stored != editor.input.text
    }) else {
        return;
    };
    let kept = format!("{stored}\n\n");
    editor.input.cursor += kept.len();
    editor.input.text.insert_str(0, &kept);
}

fn restored_buffer(text: String, cursor: usize, preferred_col: Option<u16>) -> InputBuffer {
    let mut buffer = InputBuffer::with_text(text);
    buffer.cursor = cursor;
    buffer.preferred_col = preferred_col;
    buffer.clamp_cursor();
    buffer
}
