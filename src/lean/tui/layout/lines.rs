use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Metadata about one visual line for cursor tracking and navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualLineInfo {
    pub start_byte: usize,
    pub end_byte: usize,
    /// Vector of (char_byte_offset, visual_col_start, char_width)
    pub chars: Vec<(usize, u16, u16)>,
    pub width: u16,
}

/// Computes visual line wrapping conforming to `view::wrap()`.
pub fn compute_visual_lines(text: &str, width: usize) -> Vec<VisualLineInfo> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in text.split('\n') {
        let mut line = VisualLineInfo::empty(offset);
        for word in paragraph.split_inclusive(' ') {
            line.wrap_before(&mut lines, offset, word.width().min(width), width);
            for (byte, grapheme) in word.grapheme_indices(true) {
                let at = offset + byte;
                let cells = grapheme.width() as u16;
                line.wrap_before(&mut lines, at, usize::from(cells), width);
                line.chars.push((at, line.width, cells));
                line.width += cells;
            }
            offset += word.len();
        }
        line.end_byte = offset;
        lines.push(line);
        offset += 1; // Skip the newline between paragraphs.
    }
    lines
}

impl VisualLineInfo {
    fn empty(at: usize) -> Self {
        Self {
            start_byte: at,
            end_byte: at,
            chars: Vec::new(),
            width: 0,
        }
    }

    fn wrap_before(&mut self, lines: &mut Vec<Self>, at: usize, cells: usize, width: usize) {
        if self.width > 0 && usize::from(self.width) + cells > width {
            self.end_byte = at;
            lines.push(std::mem::replace(self, Self::empty(at)));
        }
    }
}

/// Returns the visual text lines corresponding to `compute_visual_lines`.
pub fn visual_text_lines(text: &str, width: usize) -> Vec<String> {
    let lines = compute_visual_lines(text, width);
    visual_text_lines_from_layout(text, &lines)
}

/// Reuses one wrapping pass for both rendered text and cursor projection.
pub fn visual_text_lines_from_layout(text: &str, lines: &[VisualLineInfo]) -> Vec<String> {
    lines
        .iter()
        .map(|l| text[l.start_byte..l.end_byte].to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::buffer::InputBuffer;

    #[test]
    fn layout_reuse_matches_wrapping_and_cursor_projection() {
        for text in ["", "a\n", "alpha beta gamma", "e\u{301} 👩‍💻\n漢字"] {
            for width in 1..12 {
                let lines = compute_visual_lines(text, width);
                assert_eq!(
                    visual_text_lines_from_layout(text, &lines),
                    visual_text_lines(text, width)
                );
                let input = InputBuffer::with_text(text.to_owned());
                assert_eq!(
                    input.visual_cursor_from_lines(&lines),
                    input.visual_cursor(width)
                );
            }
        }
    }

    #[test]
    fn layout_reuse_scales_with_large_drafts_and_width_changes() {
        let text = "word 👩‍💻 e\u{301}\n".repeat(4_000);
        for width in [1, 8, 40, 120] {
            let lines = compute_visual_lines(&text, width);
            let rendered = visual_text_lines_from_layout(&text, &lines);
            assert_eq!(rendered.len(), lines.len());
            assert_eq!(rendered, visual_text_lines(&text, width));
            let mut input = InputBuffer::with_text(text.clone());
            input.cursor = text.len();
            assert_eq!(
                input.visual_cursor_from_lines(&lines),
                input.visual_cursor(width)
            );
        }
    }
}
