use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// The part of a one-line text around the cursor that fits `width` columns,
/// and the cursor's column in it. It never cuts a grapheme.
pub(super) fn around_cursor(text: &str, cursor: usize, width: usize) -> (&str, usize) {
    let (mut start, mut column) = (cursor, 0);
    for (index, grapheme) in text[..cursor].grapheme_indices(true).rev() {
        if column + grapheme.width() > width {
            break;
        }
        column += grapheme.width();
        start = index;
    }
    let (mut end, mut used) = (cursor, column);
    for grapheme in text[cursor..].graphemes(true) {
        if used + grapheme.width() > width {
            break;
        }
        used += grapheme.width();
        end += grapheme.len();
    }
    (&text[start..end], column)
}

/// An editable text buffer tracking content and cursor byte offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputBuffer {
    pub text: String,
    pub cursor: usize, // Byte offset in text
    pub preferred_col: Option<u16>,
}

impl InputBuffer {
    /// Shared draft editing. Submission, history and vertical navigation belong
    /// to the caller, since chat and comment dialogs handle them differently.
    pub fn edit_key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Enter if alt => self.insert_char('\n'),
            KeyCode::Char('j') if control => self.insert_char('\n'),
            KeyCode::Char('w') if control => self.delete_word_back(),
            KeyCode::Char('u') if control => self.delete_to_start(),
            KeyCode::Char('k') if control => self.delete_to_end(),
            KeyCode::Char('a') if control => self.move_home(),
            KeyCode::Char('e') if control => self.move_end(),
            KeyCode::Backspace if alt || control => self.delete_word_back(),
            KeyCode::Backspace => {
                self.backspace();
            }
            KeyCode::Delete => {
                self.delete();
            }
            KeyCode::Left if alt || control => self.move_word_left(),
            KeyCode::Right if alt || control => self.move_word_right(),
            KeyCode::Left => self.move_left(),
            KeyCode::Right => self.move_right(),
            KeyCode::Home if alt || control => self.move_buffer_start(),
            KeyCode::End if alt || control => self.move_buffer_end(),
            KeyCode::Home => self.move_home(),
            KeyCode::End => self.move_end(),
            KeyCode::Char(ch) if !control => self.insert_char(ch),
            _ => {}
        }
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            preferred_col: None,
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.preferred_col = None;
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn clamp_cursor(&mut self) {
        self.cursor = self.text.floor_char_boundary(self.cursor);
        if self.cursor < self.text.len() {
            self.cursor = self
                .text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .find(|i| *i >= self.cursor)
                .unwrap_or(self.text.len());
        }
    }

    /// Editing and horizontal movement both leave vertical column tracking.
    pub(super) fn edit_cursor(&mut self) -> usize {
        self.preferred_col = None;
        self.clamp_cursor();
        self.cursor
    }

    pub fn insert_char(&mut self, ch: char) {
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf));
    }

    pub fn insert_str(&mut self, s: &str) {
        let at = self.edit_cursor();
        self.text.insert_str(at, s);
        self.cursor += s.len();
        // Inserted text may join a grapheme that follows it.
        self.clamp_cursor();
    }

    fn erase_to(&mut self, other: usize) -> bool {
        let start = other.min(self.cursor);
        let end = other.max(self.cursor);
        self.text.drain(start..end);
        self.cursor = start;
        start != end
    }

    pub fn backspace(&mut self) -> bool {
        let previous = self.previous_grapheme();
        self.erase_to(previous)
    }

    pub fn delete(&mut self) -> bool {
        let next = self.next_grapheme();
        self.erase_to(next)
    }

    pub fn delete_word_back(&mut self) {
        let start = self.trailing_word_start();
        self.erase_to(start);
    }

    pub fn delete_to_start(&mut self) {
        let start = self.line_start();
        self.erase_to(start);
    }

    pub fn delete_to_end(&mut self) {
        let end = self.line_end();
        // At the end of a line, remove the newline itself.
        self.erase_to(if end == self.cursor && end < self.text.len() {
            end + 1
        } else {
            end
        });
    }
}
