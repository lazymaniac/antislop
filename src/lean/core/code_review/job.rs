//! The running job: the size part first, then one track for each other kind of
//! part. Each part is saved as it finishes.

use super::slot::Slot;
use super::{command, size};
use crate::lean::code_review::Pin;
use crate::lean::store::{CodeReview, PartChange, PartDone, PartKind, PartState};
use crate::lean::store::{ReviewPart, ReviewState};
use crate::lean::*;
use std::sync::OnceLock;
use std::time::Duration;

const STOPPED: &str = "stopped by you";
/// How often a job that a pause holds looks for its end.
const PAUSED: Duration = Duration::from_millis(200);

/// Runs one command, gate or judged part. `Ok` finishes the part for good;
/// `Err` says why it could not run and leaves it to be continued.
pub(super) type Dispatch = Arc<dyn Fn(&Job, &ReviewPart) -> Result<PartDone> + Send + Sync>;

/// Commands run; the agent and gate runners do not exist yet.
pub(super) fn runners() -> Dispatch {
    Arc::new(|job, part| match part.kind {
        PartKind::Command => command::run(job, part),
        _ => Err(Error::Invalid("this check is not connected yet".into())),
    })
}

pub(super) struct Job {
    /// The core, and the flag that a stop sets, for what a runner waits on.
    pub slot: Slot,
    /// The review as the job found it: what to check and how.
    pub review: CodeReview,
    pub project: PathBuf,
    dispatch: Dispatch,
    /// Parts of different tracks share one checkout.
    checkouts: Mutex<()>,
    /// The first failure to save a part, as it was raised.
    unsaved: OnceLock<String>,
}

impl Job {
    pub fn new(slot: Slot, review: CodeReview, project: PathBuf, dispatch: Dispatch) -> Self {
        Self {
            slot,
            review,
            project,
            dispatch,
            checkouts: Mutex::new(()),
            unsaved: OnceLock::new(),
        }
    }

    pub fn run(self, parts: Vec<ReviewPart>) {
        self.report(announce_progress(&self.slot.core, &self.review.id));
        let of = |kind| parts.iter().filter(move |part| part.kind == kind);
        self.track(of(PartKind::Size));
        std::thread::scope(|scope| {
            for kind in [PartKind::Command, PartKind::Gate, PartKind::Judged] {
                let parts = of(kind);
                scope.spawn(|| self.track(parts));
            }
        });
        self.conclude();
    }

    /// Whether the review was stopped; a runner returns as soon as it can.
    pub fn stopped(&self) -> bool {
        self.slot.cancel.load(Ordering::SeqCst)
    }

    /// The checkout of the reviewed commit, made when a part first needs it
    /// and removed when the job ends.
    #[cfg_attr(not(test), expect(dead_code, reason = "the runners call this"))]
    pub fn snapshot_checkout(&self) -> Result<PathBuf> {
        let _one = self.checkouts.lock().expect("review checkout mutex");
        self.pin().checkout("head", &self.review.snapshot)
    }

    fn pin(&self) -> Pin<'_> {
        Pin {
            project: &self.project,
            state: &self.slot.core.state,
            review: &self.review.id,
        }
    }

    fn track<'a>(&self, parts: impl Iterator<Item = &'a ReviewPart>) {
        for part in parts {
            let resumed = self.wait_while_paused();
            if self.stopped() {
                return;
            }
            self.keep_failure(resumed.and_then(|()| self.part(part)));
        }
    }

    /// No part starts while the session is paused; stopping ends the wait.
    fn wait_while_paused(&self) -> Result<()> {
        let store = &self.slot.core.store;
        while !self.stopped() && store.paused(&self.slot.conversation)? {
            std::thread::sleep(PAUSED);
        }
        Ok(())
    }

    fn keep_failure(&self, saved: Result<()>) {
        if let Err(error) = &saved {
            self.unsaved.get_or_init(|| error.to_string());
        }
        self.report(saved);
    }

    fn part(&self, part: &ReviewPart) -> Result<()> {
        self.set_part(part.position, PartState::Running, None)?;
        let outcome = match part.kind {
            PartKind::Size => size::run(self, part),
            _ => (self.dispatch)(self, part),
        };
        let store = &self.slot.core.store;
        let saved = outcome
            .and_then(|done| store.finish_code_review_part(&self.review.id, part.position, &done));
        let cut_off_by_stop = saved.is_err() && self.stopped();
        if cut_off_by_stop {
            return Ok(());
        }
        if let Err(error) = saved {
            self.set_part(part.position, PartState::Failed, Some(error.to_string()))?;
        }
        announce_progress(&self.slot.core, &self.review.id)
    }

    fn set_part(&self, position: u32, state: PartState, reason: Option<String>) -> Result<()> {
        let change = PartChange {
            state,
            turn: None,
            reason,
        };
        let store = &self.slot.core.store;
        store.set_code_review_part(&self.review.id, position, &change)
    }

    fn conclude(&self) {
        self.report(self.close_without_checkout());
    }

    /// The checkouts go first, so that whoever sees the final state finds none.
    fn close_without_checkout(&self) -> Result<()> {
        self.report(self.pin().discard_checkouts());
        let unfinished = self.unfinished_parts()?;
        let (state, reason) = self.ending(&unfinished);
        for position in unfinished {
            let interrupted = PartState::Interrupted;
            self.report(self.set_part(position, interrupted, reason.clone()));
        }
        let core = &self.slot.core;
        core.store
            .set_code_review_state(&self.review.id, state, reason.as_deref())?;
        announce_progress(core, &self.review.id)
    }

    fn unfinished_parts(&self) -> Result<Vec<u32>> {
        let store = &self.slot.core.store;
        let review = store.code_review(&self.slot.conversation)?;
        let parts = review.into_iter().flat_map(|review| review.parts);
        let unfinished =
            parts.filter(|part| matches!(part.state, PartState::Pending | PartState::Running));
        Ok(unfinished.map(|part| part.position).collect())
    }

    /// The final state and its reason. `complete` means that every part was
    /// tried, so a part left over by a failed save interrupts the review.
    fn ending(&self, unfinished: &[u32]) -> (ReviewState, Option<String>) {
        if self.stopped() {
            (ReviewState::Stopped, Some(STOPPED.into()))
        } else if unfinished.is_empty() {
            (ReviewState::Complete, None)
        } else {
            (ReviewState::Interrupted, self.unsaved.get().cloned())
        }
    }

    /// Shows a failure of the job's own bookkeeping as it is.
    fn report(&self, outcome: Result<()>) {
        if let Err(error) = outcome {
            let text = format!("code review: {error}");
            self.slot.core.notice(&self.slot.conversation, &text);
        }
    }
}

pub(super) fn announce_progress(core: &Core, review: &str) -> Result<()> {
    let head = core.store.review_head(review)?;
    let payload = json!({"review": review, "revision": head.revision, "state": head.state});
    core.store.append_event(
        &head.conversation,
        None,
        None,
        "code_review_progress",
        &payload,
    )?;
    Ok(())
}
