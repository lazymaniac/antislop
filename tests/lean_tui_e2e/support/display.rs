use antislop::lean::terminal::GraphemeStream;
use std::sync::Arc;
use wezterm_term::{CellAttributes, Terminal, TerminalConfiguration, TerminalSize, UnicodeVersion};

#[derive(Debug)]
struct Config;

impl TerminalConfiguration for Config {
    fn color_palette(&self) -> wezterm_term::color::ColorPalette {
        Default::default()
    }

    fn scrollback_size(&self) -> usize {
        0
    }

    fn unicode_version(&self) -> UnicodeVersion {
        UnicodeVersion::new(14)
    }

    fn normalize_output_to_unicode_nfc(&self) -> bool {
        false
    }
}

pub struct Display {
    terminal: Terminal,
    stream: GraphemeStream,
    pub raw: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: usize,
    pub y: usize,
    pub text: String,
    pub width: usize,
    pub continuation_of: Option<usize>,
    pub style: CellAttributes,
}

impl Display {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            terminal: Terminal::new(
                size(cols, rows),
                Arc::new(Config),
                "antislop-test",
                "1",
                Box::new(std::io::sink()),
            ),
            stream: GraphemeStream::default(),
            raw: Vec::new(),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.raw.extend_from_slice(bytes);
        self.stream.feed(&mut self.terminal, bytes).unwrap();
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.terminal.resize(size(cols, rows));
    }

    pub fn cursor(&self) -> (usize, i64, bool) {
        let cursor = self.terminal.cursor_pos();
        (cursor.x, cursor.y, cursor.visibility == Default::default())
    }

    pub fn cells(&self) -> Vec<Cell> {
        let screen = self.terminal.screen();
        let top = screen.scrollback_or_visible_row(0);
        let size = self.terminal.get_size();
        let mut cells = Vec::new();
        for (y, line) in screen
            .lines_in_phys_range(top..top + size.rows)
            .iter()
            .enumerate()
        {
            for cell in line.visible_cells() {
                let x = cell.cell_index();
                let width = cell.width();
                if x >= size.cols {
                    break;
                }
                cells.push(Cell {
                    x,
                    y,
                    text: cell.str().to_owned(),
                    width,
                    continuation_of: None,
                    style: cell.attrs().clone(),
                });
                for continuation in x + 1..(x + width).min(size.cols) {
                    cells.push(Cell {
                        x: continuation,
                        y,
                        text: String::new(),
                        width: 0,
                        continuation_of: Some(x),
                        style: cell.attrs().clone(),
                    });
                }
            }
        }
        cells
    }

    pub fn text(&self) -> String {
        self.lines().join("\n")
    }

    /// Find a literal spanning whole grapheme cells and return its leading cell.
    pub fn find(&self, needle: &str) -> Option<(u16, u16)> {
        self.find_from(0, needle)
    }

    /// Like `find`, starting at row `first`: the header repeats the session's
    /// subject, so text of the first message has to be looked up below it.
    pub fn find_from(&self, first: usize, needle: &str) -> Option<(u16, u16)> {
        assert!(!needle.is_empty());
        let mut cells = self.cells();
        cells.retain(|cell| cell.y >= first);
        for row in cells.chunk_by(|left, right| left.y == right.y) {
            let mut line = String::new();
            let mut starts = Vec::new();
            for cell in row.iter().filter(|cell| cell.continuation_of.is_none()) {
                starts.push((line.len(), cell.x));
                line.push_str(&cell.text);
            }
            for &(start, x) in &starts {
                let end = start + needle.len();
                if line.get(start..end) == Some(needle)
                    && (end == line.len()
                        || starts.binary_search_by_key(&end, |&(byte, _)| byte).is_ok())
                {
                    return Some((x as u16, row[0].y as u16));
                }
            }
        }
        None
    }

    fn lines(&self) -> Vec<String> {
        let mut lines = vec![String::new(); self.terminal.get_size().rows];
        for cell in self.cells() {
            lines[cell.y].push_str(&cell.text);
        }
        lines
    }
}

fn size(cols: u16, rows: u16) -> TerminalSize {
    TerminalSize {
        cols: cols.into(),
        rows: rows.into(),
        ..TerminalSize::default()
    }
}
