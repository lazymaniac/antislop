//! Whether the provider blocked a session's run. Everything here does nothing
//! until the session is told that the turn has another profile to move to.

use super::*;
use crate::config::ProviderKind;
use crate::lean::native::Prompted;
use crate::lean::native::blocks::{self, BlockCause, ProviderBlock};
use crate::lean::native::readiness::{self, ScreenState};
use layout::{
    closing_limit, judge, last_messages, limit_menu_open, server_text_at_end, without_limit_rows,
};
use std::thread;

mod layout;
mod unrecognised;

/// How long a failed run is watched for the CLI to stop working.
const BUSY_LIMIT: Duration = Duration::from_secs(2);

impl Session {
    pub(super) fn detects_blocks(&self) -> bool {
        self.fallback_available.load(Ordering::SeqCst)
    }

    /// Whether another profile can take the turn and none of its prompt is typed,
    /// or the last one is answered.
    pub(super) fn between_turns_with_fallback(&self, state: agent::SubmissionState) -> bool {
        use agent::SubmissionState::{Completed, ProvenUnsubmitted};
        self.detects_blocks() && matches!(state, ProvenUnsubmitted | Completed)
    }

    /// Before a prompt, with a fallback, a limit that `stops` reports counts
    /// only when the output ends with its message, and is taken from that
    /// message: any other row may be text of the last answer. A login screen or
    /// dialog below a dropped row still counts.
    pub(super) fn heed_only_closing_message(
        &self,
        state: agent::SubmissionState,
        screen: &str,
        (stop, limit): (Option<StopCause>, Option<stops::LimitBlock>),
        baseline: Option<&stops::StopLines>,
    ) -> (Option<StopCause>, Option<stops::LimitBlock>) {
        if stop != Some(StopCause::ProviderLimit) || !self.between_turns_with_fallback(state) {
            return (stop, limit);
        }
        match self.idle_at_limit() {
            Some(limit) => (stop, Some(limit)),
            None => {
                let rest = without_limit_rows(self.spec.provider, screen);
                let buffer = || terminal::buffer(&self.screen);
                let other = stops::fresh_stop(self.spec.provider, &rest, baseline, buffer);
                (other, None)
            }
        }
    }

    /// The limit message that ends the output of a CLI that is not working.
    fn idle_at_limit(&self) -> Option<stops::LimitBlock> {
        let visible = self.redacted_rows(usize::MAX);
        let judged = judge(self.spec.provider, &visible);
        if judged.state == ScreenState::Working {
            return None;
        }
        let now = store::now_ms();
        let block = closing_limit(self.spec.provider, &judged, now)?.with_reset_as_of(now);
        Some(stops::LimitBlock {
            raw_line: block.reason,
            reset_at_ms: block.resets_at_ms,
        })
    }

    /// Whether a limit menu's row on `screen` may count. With a fallback only an
    /// open menu does.
    pub(super) fn menu_may_count(&self, screen: &str) -> bool {
        !self.detects_blocks() || limit_menu_open(self.spec.provider, screen)
    }

    fn halted(&self, cancel: &AtomicBool) -> bool {
        cancel.load(Ordering::SeqCst) || self.stop.load(Ordering::SeqCst)
    }

    pub(super) fn forget_block(&self) {
        // With a fallback no turn parks. A flag an earlier check left on a row
        // the next one drops would keep reminders off.
        if self.detects_blocks() {
            self.parked.store(false, Ordering::SeqCst);
        }
        if let Ok(mut block) = self.block.lock() {
            *block = None;
        }
        if let Ok(mut prompted) = self.prompted.lock() {
            *prompted = None;
        }
    }

    /// Remembers what the terminal showed before the prompt is typed.
    pub(super) fn mark_prompt(&self) -> Result<()> {
        if self.detects_blocks() {
            let mut lines = HashMap::new();
            for line in terminal::buffer(&self.screen).lines() {
                *lines.entry(line.to_owned()).or_default() += 1;
            }
            *self.prompted.lock().map_err(invalid)? = Some(Prompted {
                lines,
                unrecognised: None,
            });
        }
        Ok(())
    }

    pub(super) fn redacted_tail(&self) -> String {
        self.redacted_rows(SCREEN_LINES)
    }

    fn redacted_rows(&self, count: usize) -> String {
        self.redacted(terminal::tail(&self.screen, count))
    }

    fn redacted(&self, text: String) -> String {
        text.replace(self.gateway.token(), "[REDACTED]")
    }

    /// The rows printed since the prompt was typed. A copy of a line the
    /// terminal already held then is left blank, so that it still ends a
    /// message; `None` before a prompt.
    fn fresh_output(&self) -> Option<String> {
        let mut earlier = self.prompted.lock().ok()?.as_ref()?.lines.clone();
        let buffer = terminal::scrollback_rows_text(&self.screen);
        let fresh: Vec<&str> = buffer
            .lines()
            .map(|line| match earlier.get_mut(line) {
                Some(copies) if *copies > 0 => {
                    *copies -= 1;
                    ""
                }
                _ => line,
            })
            .collect();
        Some(self.redacted(fresh.join("\n")))
    }

    fn last_shown(&self, output: &str, screen_end: &str) -> Vec<String> {
        let provider = self.spec.provider;
        let mut last = last_messages(provider, output);
        last.extend(last_messages(provider, screen_end));
        let rows = self.redacted(terminal::displayed_with_blank_lines(&self.screen));
        last.extend(server_text_at_end(provider, &rows));
        last
    }

    /// The block the screen shows once the CLI has given up: it is not
    /// working, and for an unavailable provider it is back at its ready prompt
    /// with the error as its last output. With `last_only` every cause must be
    /// the last output. Before the prompt only a login screen counts, as any
    /// other message there is replayed history.
    fn screen_block(&self, last_only: bool, exited: bool) -> Option<ProviderBlock> {
        let provider = self.spec.provider;
        let visible = self.redacted_rows(usize::MAX);
        let judged = judge(provider, &visible);
        if !exited && judged.state == ScreenState::Working {
            return None;
        }
        let last = self.last_shown(&judged.output, &judged.screen_end);
        if last_only && last.is_empty() {
            return None;
        }
        let fresh = self.fresh_output();
        let submitted = fresh.is_some();
        let retrying = judged.output.lines().any(readiness::is_retry_status);
        let block = printed_blocks(provider, fresh.as_deref().unwrap_or(&judged.output))
            .into_iter()
            .find(|block| {
                let is_last = last.contains(&block.reason);
                (submitted || block.cause == BlockCause::Login)
                    && (is_last || !last_only)
                    && (block.cause != BlockCause::Unavailable
                        || is_last && !retrying && judged.state == ScreenState::Ready)
            })?;
        let together = (last_only && block.cause == BlockCause::Quota)
            .then(|| closing_limit(provider, &judged, store::now_ms()))
            .flatten();
        Some(together.unwrap_or(block))
    }

    /// The block of a Pi run, from the error its adapter reports as final. Pi's
    /// screen is never read.
    fn pi_block(&self) -> Option<ProviderBlock> {
        self.prompted.lock().ok()?.as_ref()?;
        let report = self.pi.as_ref()?.submitted_turn().ok()??;
        self.pi_error_block(&report.final_error?)
    }

    fn pi_error_block(&self, error: &str) -> Option<ProviderBlock> {
        blocks::classify_pi(&error.replace(self.gateway.token(), "[REDACTED]"))
    }

    pub(super) fn store_block(&self, block: ProviderBlock) {
        if let Ok(mut stored) = self.block.lock() {
            *stored = Some(block.with_reset_as_of(store::now_ms()));
        }
    }

    /// Stores `block` and ends the run with the CLI's own words.
    fn give_up(&self, block: ProviderBlock, detail: &str) -> Result<()> {
        let error = match block.cause {
            BlockCause::Quota => StopCause::ProviderLimit.diagnostic(detail),
            BlockCause::Login => StopCause::LoginRequired.diagnostic(detail),
            cause => invalid(format!("[provider_{}] {detail}", cause.name())),
        };
        self.store_block(block);
        Err(error)
    }

    /// Fails a running turn whose CLI printed a final error. True while an
    /// unrecognised one is being confirmed, so that nothing is typed below it.
    pub(super) fn end_if_cli_gave_up(&self, screen: &str) -> Result<bool> {
        if !self.detects_blocks() {
            return Ok(false);
        }
        match self.screen_block(true, false) {
            Some(block) => {
                let detail = format!("{}\n{screen}", block.reason);
                self.give_up(block, &detail).map(|()| false)
            }
            None => self.end_at_unrecognised_error(screen),
        }
    }

    pub(super) fn end_if_pi_gave_up(&self, error: Option<&str>) -> Result<()> {
        if !self.detects_blocks() {
            return Ok(());
        }
        match error.and_then(|error| self.pi_error_block(error)) {
            Some(block) => {
                let detail = format!("Pi provider error: {}", block.reason);
                self.give_up(block, &detail)
            }
            None => Ok(()),
        }
    }

    /// Fails a CLI that shows a login screen before it ever connected, where it
    /// would wait for a person. A marked message line is left to the later
    /// checks: a resumed session replays it.
    pub(super) fn end_at_login_screen(&self) -> Result<()> {
        if !self.detects_blocks() || self.gateway.connected() {
            return Ok(());
        }
        let screen = self.redacted_tail();
        let login = blocks::screen_blocks(self.spec.provider, &screen).any(|(block, _)| {
            block.cause == BlockCause::Login && !block.reason.starts_with(['⎿', '■', '∷'])
        });
        if login && readiness::classify(self.spec.provider, &screen) != ScreenState::Working {
            return Err(StopCause::LoginRequired.diagnostic(screen));
        }
        Ok(())
    }

    /// Records the block of a run that failed before its prompt was typed. A
    /// CLI that never took a prompt failed before its start, whether it still
    /// runs or not.
    pub(super) fn record_early_block(&self, error: &Error, cancel: &AtomicBool) {
        if !self.detects_blocks() || self.executing.load(Ordering::SeqCst) {
            return;
        }
        self.forget_block();
        if !self.primed.load(Ordering::SeqCst) {
            self.startup_failed.store(true, Ordering::SeqCst);
        }
        self.record_block(error, cancel);
    }

    /// Records why the provider blocked the run that failed with `error`, if it
    /// did.
    pub(super) fn record_block(&self, error: &Error, cancel: &AtomicBool) {
        if !self.detects_blocks()
            || self.halted(cancel)
            || self.approval().is_some()
            || self.block.lock().map_or(true, |block| block.is_some())
        {
            return;
        }
        let error = error.to_string();
        if never_a_block(&error) {
            return;
        }
        let gave_up = [
            StopCause::ProviderLimit,
            StopCause::LoginRequired,
            StopCause::ProcessExit,
        ]
        .into_iter()
        .any(|cause| stopped_by(&error, cause));
        let shown = gave_up.then(|| self.await_block(cancel)).flatten();
        let block = shown.or_else(|| {
            (self.failed_before_start() && self.exited()).then(|| self.start_failed(&error))
        });
        if let Some(block) = block.filter(|_| !self.halted(cancel)) {
            self.store_block(block);
        }
    }

    fn start_failed(&self, error: &str) -> ProviderBlock {
        ProviderBlock::new(
            BlockCause::StartFailed,
            &error.replace(self.gateway.token(), "[REDACTED]"),
        )
    }

    /// The block of a run the caller will not restart again: it never got its
    /// prompt, and no dialog or cancellation explains why.
    pub(crate) fn start_failure(
        &self,
        error: &Error,
        cancel: &AtomicBool,
    ) -> Option<ProviderBlock> {
        let error = error.to_string();
        let error = error.strip_prefix(EXECUTION_FAILED).unwrap_or(&error);
        (self.failed_before_start()
            && !cancel.load(Ordering::SeqCst)
            && self.approval().is_none()
            && !never_a_block(error))
        .then(|| self.start_failed(error))
    }

    fn await_block(&self, cancel: &AtomicBool) -> Option<ProviderBlock> {
        let until = Instant::now() + BUSY_LIMIT;
        loop {
            let exited = self.exited();
            let block = if self.pi.is_some() {
                self.pi_block()
            } else {
                self.screen_block(false, exited)
            };
            if self.halted(cancel) {
                return None;
            }
            let drained = exited && terminal::quiet_for(&self.screen) >= SETTLE;
            if block.is_some() || drained || Instant::now() >= until {
                return block;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn printed_blocks(provider: ProviderKind, rows: &str) -> Vec<ProviderBlock> {
    let filled = terminal::without_blank_rows(rows);
    blocks::screen_blocks(provider, &filled)
        .chain(blocks::rejected_request(provider, rows))
        .map(|(block, _)| block)
        .collect()
}

fn stopped_by(error: &str, cause: StopCause) -> bool {
    error.starts_with(&format!("[{}]", cause.marker()))
}

/// Cancellation, a dialog, a stopped session and Pi's connection to the
/// gateway are never the provider's block.
fn never_a_block(error: &str) -> bool {
    error == mcp::CANCELLED
        || stopped_by(error, StopCause::UnexpectedDialog)
        || stopped_by(error, StopCause::Cancelled)
        || error.starts_with("Pi MCP transport")
}
