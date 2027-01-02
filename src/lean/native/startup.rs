//! Startup history/refusal classification.
//!
//! A resumed CLI prints an old quota line again while it replays its history,
//! so that line is not, by itself, a live refusal. Until the provider shows
//! where history ends (its empty composer, or the Pi adapter's own status),
//! only a live quota menu proves a refusal; after it, only occurrences beyond
//! the replayed ones do. A fresh launch has no history, so a visible limit is
//! always live.

use super::readiness;
use super::stops::{self, LimitBlock, StopLines};
use crate::config::ProviderKind;

/// The provider's own evidence that history replay is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HistoryBoundary {
    /// The composer line observed in the PTY output.
    Composer(String),
    /// The ready/idle status Pi's adapter published for this launch.
    PiAdapter(String),
}

#[derive(Debug, Default)]
pub(crate) struct StartupObservation {
    pub limit: Option<LimitBlock>,
    /// What proves that `limit` is live.
    pub evidence: Vec<String>,
}

pub(crate) struct StartupTracker {
    resumed: bool,
    /// Where history ended, and the stop lines it held.
    boundary: Option<(HistoryBoundary, StopLines)>,
}

impl StartupTracker {
    pub(crate) fn new(resumed: bool) -> Self {
        Self {
            resumed,
            boundary: None,
        }
    }

    /// Observe one terminal snapshot. `pi_boundary` comes only from Pi's
    /// validated adapter status. `settled` means MCP tools were discovered and
    /// output is quiet: it permits looking for the composer, and is never a
    /// boundary on its own.
    pub(crate) fn observe(
        &mut self,
        provider: ProviderKind,
        buffer: &str,
        tail: &str,
        now_ms: i64,
        pi_boundary: Option<HistoryBoundary>,
        settled: bool,
    ) -> StartupObservation {
        if !self.resumed {
            return live(
                stops::limit_beyond(provider, tail, buffer, &StopLines::new(), now_ms),
                "fresh launch without history".into(),
            );
        }
        if self.boundary.is_none() {
            self.boundary = match pi_boundary {
                // Adapter status and terminal drawing are separate streams, so
                // what is on screen now may still be history.
                Some(pi) => Some((pi, stops::stop_lines(provider, buffer))),
                None if settled => composer_boundary(provider, buffer),
                None => None,
            };
        }
        if let Some((boundary, history)) = &self.boundary {
            let limit = stops::limit_beyond(provider, tail, buffer, history, now_ms);
            if limit.is_some() {
                return live(limit, format!("printed after history ended: {boundary:?}"));
            }
        }
        if let Some((limit, status)) =
            stops::live_limit(provider, tail, || buffer.to_owned(), now_ms)
        {
            // History is never interactive, so the menu belongs to a limit
            // that is active now, even when its line reads like a replayed one.
            return live(Some(limit), format!("live provider quota menu: {status}"));
        }
        StartupObservation::default()
    }
}

fn live(limit: Option<LimitBlock>, evidence: String) -> StartupObservation {
    StartupObservation {
        evidence: limit.iter().map(|_| evidence.clone()).collect(),
        limit,
    }
}

/// The last empty composer in `buffer`, with the stop lines printed above it.
/// One that stands there while the history is still to come ends nothing.
fn composer_boundary(provider: ProviderKind, buffer: &str) -> Option<(HistoryBoundary, StopLines)> {
    if readiness::is_resuming(provider, buffer) {
        return None;
    }
    let lines = buffer.lines().collect::<Vec<_>>();
    let at = lines
        .iter()
        .rposition(|line| readiness::is_composer(provider, line))?;
    Some((
        HistoryBoundary::Composer(lines[at].trim().to_owned()),
        stops::stop_lines(provider, &lines[..at].join("\n")),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    const LIMIT: &str = "⎿  You've hit your 5-hour limit · resets 1:10pm (Europe/Warsaw)";
    const CLAUDE: ProviderKind = ProviderKind::Claude;

    fn now() -> i64 {
        "2026-01-15T10:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond()
    }

    fn see(tracker: &mut StartupTracker, screen: &str, settled: bool) -> StartupObservation {
        tracker.observe(CLAUDE, screen, screen, now(), None, settled)
    }

    #[test]
    fn native_startup_quota_on_a_fresh_launch_is_live_in_every_snapshot() {
        let mut tracker = StartupTracker::new(false);
        for (screen, settled) in [
            (LIMIT.to_owned(), false),
            // The composer drawn below it does not turn the line into history.
            (format!("{LIMIT}\n❯"), true),
        ] {
            let seen = see(&mut tracker, &screen, settled);
            let limit = seen.limit.unwrap();
            assert_eq!(limit.raw_line, LIMIT);
            assert_eq!(limit.reset_at_ms, Some(now() + 130 * 60_000));
            assert_eq!(seen.evidence.len(), 1);
        }
        assert!(
            see(&mut tracker, "Limits are discussed here", true)
                .limit
                .is_none()
        );
    }

    #[test]
    fn native_startup_quota_history_needs_a_boundary_before_it_can_park() {
        let mut tracker = StartupTracker::new(true);
        let history = format!("❯ earlier prompt\n{LIMIT}");
        // Repeated lines, silence and MCP discovery prove nothing.
        let twice = format!("{history}\n{history}");
        assert!(see(&mut tracker, &history, false).limit.is_none());
        assert!(see(&mut tracker, &twice, true).limit.is_none());
        // A composer seen while output still arrives is not a boundary.
        let ready = format!("{twice}\n❯");
        assert!(see(&mut tracker, &ready, false).limit.is_none());
        assert!(tracker.boundary.is_none());
        assert!(see(&mut tracker, &ready, true).limit.is_none());
        assert!(tracker.boundary.is_some());
        // The identical line printed once more is a refusal.
        let refused = see(&mut tracker, &format!("{twice}\n{LIMIT}\n❯"), true);
        assert_eq!(refused.limit.unwrap().raw_line, LIMIT);
        assert!(refused.evidence[0].contains("Composer"));
    }

    #[test]
    fn native_startup_quota_menu_is_live_without_a_boundary() {
        let mut tracker = StartupTracker::new(true);
        let menu =
            format!("{LIMIT}\nWhat do you want to do?\n❯ 1. Stop and wait for limit to reset");
        let seen = see(&mut tracker, &menu, false);
        assert_eq!(seen.limit.unwrap().raw_line, LIMIT);
        assert!(seen.evidence[0].contains("Stop and wait for limit to reset"));
        // Someone writing about the menu is not the menu.
        let prose = format!("{LIMIT}\nChoose \"Stop and wait for limit to reset\".");
        assert!(see(&mut tracker, &prose, false).limit.is_none());
    }

    #[test]
    fn native_startup_quota_pi_adapter_status_bounds_resumed_history() {
        let line = "error: quota exceeded";
        let status = || Some(HistoryBoundary::PiAdapter("generation=0 idle=true".into()));
        let mut tracker = StartupTracker::new(true);
        let mut see = |screen: &str, boundary| {
            tracker.observe(ProviderKind::Pi, screen, screen, now(), boundary, true)
        };
        assert!(see(line, None).limit.is_none());
        assert!(see(line, status()).limit.is_none());
        let refused = see(&format!("{line}\n{line}"), status());
        assert!(refused.limit.is_some());
        assert!(refused.evidence[0].contains("PiAdapter"));
    }
}
