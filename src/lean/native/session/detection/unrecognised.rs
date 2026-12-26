//! Ending a turn at an error of the CLI's own that no rule recognises. The turn
//! fails with that error and records no block.

use super::layout::{above_input_box, judge};
use super::*;
use crate::lean::agent::persisted_error;

impl Session {
    /// Fails a turn whose idle CLI has ended its output with such an error for
    /// [`BUSY_LIMIT`]. True while it has not been there that long.
    pub(super) fn end_at_unrecognised_error(&self, screen: &str) -> Result<bool> {
        let shown = self.unrecognised_error_at_idle();
        let mut prompted = self.prompt_lines.lock().map_err(invalid)?;
        let Some(prompted) = prompted.as_mut() else {
            return Ok(false);
        };
        let held = prompted.unrecognised.take();
        prompted.unrecognised = shown.map(|message| match held {
            Some((error, since)) if error == message => (error, since),
            _ => (message, Instant::now()),
        });
        match &prompted.unrecognised {
            Some((message, since)) if since.elapsed() >= BUSY_LIMIT => {
                Err(invalid(format!("{}\n{screen}", persisted_error(message))))
            }
            pending => Ok(pending.is_some()),
        }
    }

    /// The error printed since the prompt that ends the output of a CLI that
    /// is neither working nor retrying.
    fn unrecognised_error_at_idle(&self) -> Option<String> {
        let provider = self.spec.provider;
        let judged = judge(provider, &self.redacted_rows(usize::MAX));
        let retrying = judged.output.lines().any(readiness::is_retry_status);
        if judged.state != ScreenState::Ready || retrying {
            return None;
        }
        let rows = self.redacted(terminal::scrollback_rows_text(&self.screen));
        let error = blocks::unrecognised_error(provider, &above_input_box(provider, &rows))?;
        let fresh = self.fresh_output()?;
        fresh
            .lines()
            .any(|row| row == error.first_row)
            .then_some(error.message)
    }
}
