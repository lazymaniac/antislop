//! Which limit on the screen is the CLI's own and which is only quoted. Without
//! a fallback every limit that `stops` reports counts.

use super::layout::{Judged, closing_limit, judge, limit_menu_open, without_limit_rows};
use super::*;

impl Session {
    /// With a fallback, a limit that `stops` reports may be text of an answer
    /// or of a tool. Before a prompt it counts only when the output ends with
    /// its message, and is taken from that message; in a running turn only
    /// when [`Self::limit_ends_turn`]. A login screen or dialog below a dropped
    /// row still counts.
    pub(in crate::lean::native::session) fn heed_limit(
        &self,
        state: agent::SubmissionState,
        screen: &str,
        (stop, limit): (Option<StopCause>, Option<stops::LimitBlock>),
        baseline: Option<&stops::StopLines>,
    ) -> (Option<StopCause>, Option<stops::LimitBlock>) {
        if stop != Some(StopCause::ProviderLimit) || !self.detects_blocks() {
            return (stop, limit);
        }
        let counted = if self.between_turns_with_fallback(state) {
            self.idle_at_limit().map(Some)
        } else {
            (self.exited() || self.limit_ends_turn(screen)).then_some(limit)
        };
        match counted {
            Some(limit) => (stop, limit),
            None => {
                let rest = without_limit_rows(self.spec.provider, screen);
                let buffer = || terminal::buffer(&self.screen);
                let other = stops::fresh_stop(self.spec.provider, &rest, baseline, buffer);
                (other, None)
            }
        }
    }

    /// Whether a limit in the running turn of a live CLI is real. A real one
    /// may be followed by a row, or be worded in a way, that no shape knows, so
    /// the limit of a silent CLI counts too. Pi's screen is never trusted.
    fn limit_ends_turn(&self, screen: &str) -> bool {
        if let Some(pi) = &self.pi {
            let report = pi.submitted_turn().ok().flatten();
            return report.is_some_and(|report| report.final_error.is_some());
        }
        limit_menu_open(self.spec.provider, screen)
            || self.idle_at_limit().is_some()
            || terminal::quiet_for(&self.screen) >= LIMIT_SILENCE && self.approval().is_none()
    }

    /// The limit message that ends the output of a CLI that is not working.
    fn idle_at_limit(&self) -> Option<stops::LimitBlock> {
        let visible = self.redacted_rows(usize::MAX);
        let judged = judge(self.spec.provider, &visible);
        if judged.state == ScreenState::Working {
            return None;
        }
        let now = store::now_ms();
        let block = closing_limit(self.spec.provider, &judged, now, None)?.with_reset_as_of(now);
        Some(stops::LimitBlock {
            raw_line: block.reason,
            reset_at_ms: block.resets_at_ms,
        })
    }

    /// The quota block to store for `found`: the message printed since the
    /// prompt that the output ends with, and its reset. Without one `found` may
    /// be quoted, so no time is read from it.
    pub(super) fn quota_block(
        &self,
        found: ProviderBlock,
        judged: &Judged,
        fresh: Option<&str>,
    ) -> ProviderBlock {
        let now = store::now_ms();
        closing_limit(self.spec.provider, judged, now, fresh)
            .map_or(found, |closing| closing.with_reset_as_of(now))
    }

    /// Whether a limit menu's row on `screen` may count. With a fallback only an
    /// open menu does.
    pub(in crate::lean::native::session) fn menu_may_count(&self, screen: &str) -> bool {
        !self.detects_blocks() || limit_menu_open(self.spec.provider, screen)
    }
}
