//! Live, read-only output of a running project check, shown where the agent's
//! terminal usually is. The runtime writes the output to a log; only its end
//! is read, so a long log costs no more than a short one.
use super::view::{clean_line, wrap};
use super::*;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TAIL: u64 = 256 * 1024;
const REFRESH: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CheckOutput {
    log: PathBuf,
    read_at: Option<Instant>,
    length: u64,
    lines: Vec<String>,
    /// Rows between the last shown row and the end; 0 follows the output.
    above_end: usize,
}

impl CheckOutput {
    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect, log: &Path, theme: &Theme) {
        self.refresh(log);
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        if width == 0 || height == 0 {
            return;
        }
        let mut rows = self.last_rows(width, height + self.above_end, theme);
        self.above_end = self.above_end.min(rows.len().saturating_sub(height));
        rows.truncate(rows.len() - self.above_end);
        let shown = rows.split_off(rows.len().saturating_sub(height));
        let text = if shown.is_empty() {
            vec![Line::styled("no output yet", theme.dim())]
        } else {
            shown.into_iter().map(Line::raw).collect()
        };
        frame.render_widget(Paragraph::new(text).style(theme.text()), area);
    }

    /// Positive moves towards older output.
    pub(super) fn scroll(&mut self, rows: isize) {
        self.above_end = self.above_end.saturating_add_signed(rows);
    }

    pub(super) fn follow(&mut self) {
        self.above_end = 0;
    }

    /// The last `count` rows, wrapping no more lines than they need.
    fn last_rows(&self, width: usize, count: usize, theme: &Theme) -> Vec<String> {
        let mut rows = Vec::new();
        for line in self.lines.iter().rev() {
            if rows.len() >= count {
                break;
            }
            let mut wrapped = wrap(&theme.clean(line), width);
            if wrapped.is_empty() {
                wrapped.push(String::new());
            }
            rows.extend(wrapped.into_iter().rev());
        }
        rows.truncate(count);
        rows.reverse();
        rows
    }

    fn refresh(&mut self, log: &Path) {
        if self.log != log {
            *self = Self {
                log: log.to_owned(),
                ..Self::default()
            };
        } else if self.read_at.is_some_and(|at| at.elapsed() < REFRESH) {
            return;
        }
        self.read_at = Some(Instant::now());
        match read_tail(log) {
            Ok((length, _)) if length == self.length => {}
            Ok((length, text)) => self.replace(length, &text),
            Err(error) => self.lines = vec![format!("could not read {}: {error}", log.display())],
        }
    }

    fn replace(&mut self, length: u64, text: &str) {
        if self.above_end > 0 {
            // Hold the rows being read in place while new ones arrive below.
            let added = usize::try_from(length.saturating_sub(self.length)).unwrap_or(usize::MAX);
            let start = text.floor_char_boundary(text.len().saturating_sub(added));
            self.above_end += text[start..].matches('\n').count();
        }
        self.length = length;
        self.lines = text.lines().map(last_state).collect();
    }
}

/// A line as a terminal shows it: a progress bar overwrites itself after `\r`.
fn last_state(line: &str) -> String {
    let shown = line.split('\r').rfind(|part| !part.is_empty());
    clean_line(shown.unwrap_or_default())
}

fn read_tail(log: &Path) -> std::io::Result<(u64, String)> {
    let mut file = std::fs::File::open(log)?;
    let length = file.metadata()?.len();
    let start = length.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // The first line of a cut log is only a part of a line.
    let whole = match text.split_once('\n') {
        Some((_, rest)) if start > 0 => rest.to_owned(),
        _ => text.into_owned(),
    };
    Ok((length, whole))
}

impl App {
    /// The log of the project check that takes the place of `role`'s terminal.
    pub(super) fn check_log(&self, role: &str) -> Option<PathBuf> {
        taskinfo::check_log(&self.view, role).map(Path::to_owned)
    }

    /// While a check is shown, its view takes the input: nobody should type
    /// into an agent they cannot see. True when the input was handled here.
    pub(super) fn check_output_takes(
        &mut self,
        role: &str,
        input: &crate::lean::terminal::Input,
    ) -> bool {
        use crate::lean::terminal::Input;
        if self.check_log(role).is_none() {
            return false;
        }
        let page = self.details.as_ref().map_or(10, |details| {
            isize::try_from(details.native_areas[0].height.max(2) - 1).unwrap_or(10)
        });
        let rows = match input {
            Input::Key { event } => match event.code {
                KeyCode::PageUp => Some(page),
                KeyCode::PageDown => Some(-page),
                KeyCode::Up => Some(1),
                KeyCode::Down => Some(-1),
                KeyCode::End => Some(isize::MIN),
                _ => None,
            },
            Input::Mouse { event } => match event.kind {
                MouseEventKind::ScrollUp => Some(3),
                MouseEventKind::ScrollDown => Some(-3),
                _ => return true,
            },
            Input::Scroll { .. } => return true,
            Input::Paste { .. } => {
                self.recover_native_input(&self.active_conversation_key(), role, input.clone());
                None
            }
        };
        match (rows, &mut self.details) {
            (Some(isize::MIN), Some(details)) => details.check_output.follow(),
            (Some(rows), Some(details)) => details.check_output.scroll(rows),
            _ => {
                self.notice = Some("Project checks run now; this view is read-only.".into());
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "check_output/tests.rs"]
mod tests;
