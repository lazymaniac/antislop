//! Whether the provider blocked a session's run. Everything here does nothing
//! until the session is told that the turn has another profile to move to.

use super::*;
use crate::config::ProviderKind;
use crate::lean::native::blocks::{self, BlockCause, ProviderBlock};
use crate::lean::native::readiness::{self, ScreenState};

/// How long a failed run is watched for the CLI to stop working.
const BUSY_LIMIT: Duration = Duration::from_secs(2);

impl Session {
    fn detects_blocks(&self) -> bool {
        self.fallback_available.load(Ordering::SeqCst)
    }

    fn halted(&self, cancel: &AtomicBool) -> bool {
        cancel.load(Ordering::SeqCst) || self.stop.load(Ordering::SeqCst)
    }

    pub(super) fn forget_block(&self) {
        if let Ok(mut block) = self.block.lock() {
            *block = None;
        }
        if let Ok(mut lines) = self.prompt_lines.lock() {
            *lines = None;
        }
    }

    /// Remembers what the terminal showed before the prompt is typed.
    pub(super) fn mark_prompt(&self) -> Result<()> {
        if self.detects_blocks() {
            let mut lines = HashMap::new();
            for line in terminal::buffer(&self.screen).lines() {
                *lines.entry(line.to_owned()).or_default() += 1;
            }
            *self.prompt_lines.lock().map_err(invalid)? = Some(lines);
        }
        Ok(())
    }

    pub(super) fn redacted_tail(&self) -> String {
        self.redacted_rows(SCREEN_LINES)
    }

    fn redacted_rows(&self, count: usize) -> String {
        terminal::tail(&self.screen, count).replace(self.gateway.token(), "[REDACTED]")
    }

    /// The lines printed since the prompt was typed, without the copies the
    /// terminal already held then; `None` before a prompt.
    fn fresh_output(&self) -> Option<String> {
        let mut earlier = self.prompt_lines.lock().ok()?.clone()?;
        let buffer = terminal::buffer(&self.screen);
        let fresh: Vec<&str> = buffer
            .lines()
            .filter(|line| match earlier.get_mut(*line) {
                Some(copies) if *copies > 0 => {
                    *copies -= 1;
                    false
                }
                _ => true,
            })
            .collect();
        Some(fresh.join("\n").replace(self.gateway.token(), "[REDACTED]"))
    }

    /// The block the screen shows once the CLI has given up: it is not
    /// working, and for an unavailable provider it is back at its ready prompt
    /// with the error as its last output. With `last_only` every cause must be
    /// the last output. Before the prompt only a login screen counts, as any
    /// other message there is replayed history.
    fn screen_block(&self, last_only: bool, exited: bool) -> Option<ProviderBlock> {
        let provider = self.spec.provider;
        let visible = self.redacted_rows(usize::MAX);
        let Judged {
            output,
            screen_end,
            state,
        } = judge(provider, &visible);
        if !exited && state == ScreenState::Working {
            return None;
        }
        let mut last = last_messages(provider, &output);
        last.extend(last_messages(provider, &screen_end));
        if last_only && last.is_empty() {
            return None;
        }
        let fresh = self.fresh_output();
        let submitted = fresh.is_some();
        let retrying = output.lines().any(readiness::is_retry_status);
        blocks::screen_blocks(provider, fresh.as_deref().unwrap_or(&output))
            .map(|(block, _)| block)
            .find(|block| {
                let is_last = last.contains(&block.reason);
                (submitted || block.cause == BlockCause::Login)
                    && (is_last || !last_only)
                    && (block.cause != BlockCause::Unavailable
                        || is_last && !retrying && state == ScreenState::Ready)
            })
    }

    /// The block of a Pi run, from the error its adapter reports as final. Pi's
    /// screen is never read.
    fn pi_block(&self) -> Option<ProviderBlock> {
        self.prompt_lines.lock().ok()?.as_ref()?;
        let report = self.pi.as_ref()?.submitted_turn().ok()??;
        self.pi_error_block(&report.final_error?)
    }

    fn pi_error_block(&self, error: &str) -> Option<ProviderBlock> {
        blocks::classify_pi(&error.replace(self.gateway.token(), "[REDACTED]"))
    }

    fn store_block(&self, block: ProviderBlock) {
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

    /// Fails a running turn whose CLI printed a final provider error.
    pub(super) fn end_if_cli_gave_up(&self, screen: &str) -> Result<()> {
        if !self.detects_blocks() {
            return Ok(());
        }
        match self.screen_block(true, false) {
            Some(block) => {
                let detail = format!("{}\n{screen}", block.reason);
                self.give_up(block, &detail)
            }
            None => Ok(()),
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
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn exited(&self) -> bool {
        self.terminal
            .lock()
            .is_ok_and(|mut terminal| terminal.exited().is_some())
    }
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

struct Judged {
    output: String,
    screen_end: String,
    state: ScreenState,
}

fn judge(provider: ProviderKind, screen: &str) -> Judged {
    let lines: Vec<&str> = screen.lines().collect();
    let last_lines = |lines: &[&str]| lines[lines.len().saturating_sub(SCREEN_LINES)..].join("\n");
    let screen_end = last_lines(&lines);
    let Some(top) = input_box(provider, &lines) else {
        return Judged {
            state: readiness::classify(provider, &screen_end),
            output: screen_end.clone(),
            screen_end,
        };
    };
    let output = last_lines(&lines[..top]);
    let interruptible = lines[top + 3..]
        .iter()
        .any(|line| line.to_ascii_lowercase().contains("esc to interrupt"));
    let above = output.lines().next_back().unwrap_or_default();
    let state = if interruptible || readiness::classify(provider, above) == ScreenState::Working {
        ScreenState::Working
    } else {
        ScreenState::Ready
    };
    Judged {
        output,
        screen_end,
        state,
    }
}

fn input_box(provider: ProviderKind, lines: &[&str]) -> Option<usize> {
    let glyph = match provider {
        ProviderKind::Claude => '❯',
        ProviderKind::Codex => '›',
        _ => return None,
    };
    let is_rule = |line: &str| !line.is_empty() && line.chars().all(|c| c == '─');
    let is_prompt = |line: &str| {
        line.strip_prefix(glyph).is_some_and(|text| {
            text.trim_start().split_once('.').is_none_or(|(number, _)| {
                number.is_empty() || !number.chars().all(|c| c.is_ascii_digit())
            })
        })
    };
    lines
        .windows(3)
        .rposition(|rows| is_rule(rows[0]) && is_prompt(rows[1]) && is_rule(rows[2]))
}

/// The messages that end the screen's output, ignoring the empty input box and
/// its ready prompt below them.
fn last_messages(provider: ProviderKind, screen: &str) -> Vec<String> {
    let mut lines: Vec<&str> = screen.lines().collect();
    while lines.last().is_some_and(|line| {
        line.chars()
            .all(|c| c.is_whitespace() || ('\u{2500}'..='\u{257f}').contains(&c))
            || readiness::is_ready_prompt(provider, line)
    }) {
        lines.pop();
    }
    blocks::screen_blocks(provider, &lines.join("\n"))
        .filter(|(_, end)| end + 1 == lines.len())
        .map(|(block, _)| block.reason)
        .collect()
}
