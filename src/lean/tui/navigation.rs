use super::buffer::InputBuffer;
use unicode_segmentation::UnicodeSegmentation;

impl InputBuffer {
    pub(super) fn previous_grapheme(&mut self) -> usize {
        let at = self.edit_cursor();
        self.text[..at]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    pub(super) fn next_grapheme(&mut self) -> usize {
        let at = self.edit_cursor();
        at + self.text[at..].graphemes(true).next().map_or(0, str::len)
    }

    pub(super) fn trailing_word_start(&mut self) -> usize {
        let at = self.edit_cursor();
        self.text[..at]
            .grapheme_indices(true)
            .rev()
            .skip_while(whitespace)
            .take_while(|g| !whitespace(g))
            .last()
            .map_or(0, |(i, _)| i)
    }

    pub(super) fn line_start(&mut self) -> usize {
        let at = self.edit_cursor();
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    pub(super) fn line_end(&mut self) -> usize {
        let at = self.edit_cursor();
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |i| at + i)
    }

    pub fn move_left(&mut self) {
        self.cursor = self.previous_grapheme();
    }

    pub fn move_right(&mut self) {
        self.cursor = self.next_grapheme();
    }

    pub fn move_word_left(&mut self) {
        self.cursor = self.trailing_word_start();
    }

    pub fn move_word_right(&mut self) {
        let at = self.edit_cursor();
        self.cursor = self.text[at..]
            .grapheme_indices(true)
            .skip_while(|g| !whitespace(g))
            .find(|g| !whitespace(g))
            .map_or(self.text.len(), |(i, _)| at + i);
    }

    pub fn move_home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn move_end(&mut self) {
        self.cursor = self.line_end();
    }

    pub fn move_buffer_start(&mut self) {
        self.preferred_col = None;
        self.cursor = 0;
    }

    pub fn move_buffer_end(&mut self) {
        self.preferred_col = None;
        self.cursor = self.text.len();
    }
}

fn whitespace((_, grapheme): &(usize, &str)) -> bool {
    grapheme.chars().all(char::is_whitespace)
}
