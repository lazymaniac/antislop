//! What the holder of `<state>/core.lock` writes into it: its pid and, while
//! a daemon cannot be reached yet, the phase of its start.

use crate::{Error, Result};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::lean) enum StartPhase {
    Starting,
    Migrating,
}

impl StartPhase {
    fn line(self) -> &'static str {
        match self {
            Self::Starting => "starting\n",
            Self::Migrating => "migrating\n",
        }
    }
}

fn pid_line() -> String {
    format!("{}\n", std::process::id())
}

/// The holder's pid lets a frontend name a daemon it cannot reach.
pub(in crate::lean) fn record_owner(lock: &File) -> Result<()> {
    replace_from(lock, 0, &pid_line())
}

/// Replaces what follows the pid line, which stays in place so that readers
/// find the pid at every moment. Only for the process that recorded itself.
pub(in crate::lean) fn record_phase(lock: &File, phase: Option<StartPhase>) -> Result<()> {
    let kept = pid_line().len() as u64;
    replace_from(lock, kept, phase.map_or("", StartPhase::line))
}

fn replace_from(lock: &File, kept: u64, text: &str) -> Result<()> {
    lock.set_len(kept)
        .and_then(|()| lock.write_all_at(text.as_bytes(), kept))
        .map_err(|error| {
            Error::Invalid(format!(
                "cannot record this daemon in the core.lock of its state directory: {error}"
            ))
        })
}

/// The recorded pid and start phase. They mean something only while the lock
/// is held, because a crashed daemon leaves its lines behind.
pub(super) fn start_phase(state: &Path) -> Option<(u32, StartPhase)> {
    let text = std::fs::read_to_string(state.join("core.lock")).ok()?;
    let (pid, line) = text.split_once('\n')?;
    let phase = match line {
        "" => return None,
        line if line == StartPhase::Migrating.line() => StartPhase::Migrating,
        // A line caught half written, or one of a newer build.
        _ => StartPhase::Starting,
    };
    Some((pid.parse().ok()?, phase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::state_lock_owner;

    #[test]
    fn the_pid_stays_on_its_line_through_every_phase() {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join("core.lock");
        let lock = File::create(&path).unwrap();
        std::fs::write(&path, "left by a crashed daemon\nmigrating\n").unwrap();
        record_owner(&lock).unwrap();
        let own = std::process::id();
        for phase in [
            Some(StartPhase::Starting),
            Some(StartPhase::Migrating),
            Some(StartPhase::Starting),
            None,
        ] {
            record_phase(&lock, phase).unwrap();
            assert_eq!(state_lock_owner(state.path()), Some(own), "{phase:?}");
            assert_eq!(start_phase(state.path()), phase.map(|phase| (own, phase)));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), pid_line());
    }

    #[test]
    fn a_failed_write_names_the_lock_file() {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join("core.lock");
        File::create(&path).unwrap();
        let read_only = File::open(&path).unwrap();
        for result in [record_owner(&read_only), record_phase(&read_only, None)] {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("core.lock"), "{error}");
        }
    }

    #[test]
    fn an_incomplete_or_unknown_phase_counts_as_starting() {
        let state = tempfile::tempdir().unwrap();
        for text in ["7\nmigr", "7\nmigrating", "7\nindexing\n", "7\n\n"] {
            std::fs::write(state.path().join("core.lock"), text).unwrap();
            let found = start_phase(state.path());
            assert_eq!(found, Some((7, StartPhase::Starting)), "{text:?}");
            assert_eq!(state_lock_owner(state.path()), Some(7), "{text:?}");
        }
        for text in ["", "7", "7\n"] {
            std::fs::write(state.path().join("core.lock"), text).unwrap();
            assert_eq!(start_phase(state.path()), None, "{text:?}");
        }
    }
}
