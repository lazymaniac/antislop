//! How long a frontend keeps asking a daemon that does not answer yet.

use super::*;
use crate::lean::daemon::lock_record::{self, StartPhase};

#[cfg(test)]
mod tests;

/// The longest one connect waits for a start phase to end.
const START_PHASE_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// Allowed without a start phase, counted from the last time one was seen.
    pub(super) quiet: Duration,
    /// When the connect stops waiting for a phase that is still recorded.
    pub(super) phase_end: Instant,
}

impl Limits {
    pub(super) fn new(quiet: Duration) -> Self {
        Self {
            quiet,
            phase_end: Instant::now() + START_PHASE_LIMIT,
        }
    }
}

pub(super) struct Patience<'a> {
    state: &'a Path,
    limits: Limits,
    /// Unset while a phase is recorded: the quiet limit starts after it.
    quiet_end: Option<Instant>,
}

impl<'a> Patience<'a> {
    pub(super) fn new(state: &'a Path, limits: Limits) -> Self {
        Self {
            state,
            limits,
            quiet_end: Some(Instant::now() + limits.quiet),
        }
    }

    /// Called after the daemon did not answer. True to ask again; false once
    /// the quiet limit has passed, for the caller to say what is wrong. Fails
    /// when a phase outlasts the connect.
    pub(super) fn keeps_waiting(&mut self) -> Result<bool> {
        let recorded = match state_locked(self.state)? {
            true => lock_record::start_phase(self.state),
            false => None,
        };
        let now = Instant::now();
        let Some((pid, phase)) = recorded else {
            return Ok(now < *self.quiet_end.get_or_insert(now + self.limits.quiet));
        };
        if now >= self.limits.phase_end {
            return Err(still_busy(pid, phase));
        }
        self.quiet_end = None;
        Ok(true)
    }
}

fn still_busy(pid: u32, phase: StartPhase) -> Error {
    let doing = match phase {
        StartPhase::Starting => "starting",
        StartPhase::Migrating => "migrating stored checkouts",
    };
    Error::Invalid(format!(
        "the daemon (pid {pid}) is still {doing}; no work is lost. Leave it running and try again \
         shortly"
    ))
}
