//! The running job: the size part first, then the tracks side by side: one of
//! command and gate parts and one for each lane of judged parts. Each part is
//! saved as it finishes.

use super::slot::Slot;
use super::{command, judged, size};
use crate::lean::code_review::{Pin, measure_sizes};
use crate::lean::code_size::Report;
use crate::lean::store::{CodeReview, PartChange, PartDone, PartKind, PartState};
use crate::lean::store::{ReviewPart, ReviewState};
use crate::lean::*;
use std::sync::OnceLock;
use std::time::Duration;

const STOPPED: &str = "stopped by you";
const GATES_CHECKOUT: &str = "gates";
/// How often a job that a pause holds looks for its end.
const PAUSED: Duration = Duration::from_millis(200);

/// Runs one command, gate or judged part. `Ok` finishes the part for good;
/// `Err` says why it could not run and leaves it to be continued.
pub(super) type Dispatch = Arc<dyn Fn(&Job, &ReviewPart) -> Result<PartDone> + Send + Sync>;

/// The job runs the size part itself, and no review has a summary part.
pub(super) fn runners() -> Dispatch {
    Arc::new(|job, part| match part.kind {
        PartKind::Command => command::run(job, part),
        PartKind::Gate | PartKind::Judged => judged::run(job, part),
        PartKind::Size | PartKind::Summary => Err(Error::Invalid(format!(
            "no runner for a {:?} part",
            part.kind
        ))),
    })
}

pub(super) struct Job {
    /// The core, and the flag that a stop sets, for what a runner waits on.
    pub slot: Slot,
    /// The review as the job found it: what to check and how.
    pub review: CodeReview,
    /// Holds the snapshot.
    pub repository: PathBuf,
    dispatch: Dispatch,
    /// Parts of different tracks share one checkout.
    checkouts: Mutex<()>,
    /// Measuring reads the whole snapshot, so the parts share one measurement.
    sizes: OnceLock<Option<Report>>,
    /// The first failure to save a part, as it was raised.
    unsaved: OnceLock<String>,
}

impl Job {
    pub fn new(slot: Slot, review: CodeReview, repository: PathBuf, dispatch: Dispatch) -> Self {
        Self {
            slot,
            review,
            repository,
            dispatch,
            checkouts: Mutex::new(()),
            sizes: OnceLock::new(),
            unsaved: OnceLock::new(),
        }
    }

    pub fn run(self, parts: Vec<ReviewPart>) {
        self.report(announce_progress(&self.slot.core, &self.review.id));
        let size = |part: &&ReviewPart| part.kind == PartKind::Size;
        self.track(parts.iter().filter(size));
        let others = parts.iter().filter(|part| !size(part));
        std::thread::scope(|scope| {
            for track in tracks(others) {
                scope.spawn(|| self.track(track.into_iter()));
            }
        });
        self.conclude();
    }

    /// Whether the review was stopped; a runner returns as soon as it can.
    pub fn stopped(&self) -> bool {
        self.slot.cancel.load(Ordering::SeqCst)
    }

    /// The measured sizes of the whole scope; `None` when they are not
    /// measured.
    pub fn sizes(&self) -> Result<Option<&Report>> {
        if let Some(sizes) = self.sizes.get() {
            return Ok(sizes.as_ref());
        }
        let scope = size::measured_scope(&self.review);
        let measured = measure_sizes(&self.repository, &scope, &self.review.limits)?;
        Ok(self.sizes.get_or_init(|| measured).as_ref())
    }

    /// The checkout `name` of the reviewed commit, unchanged: one that an
    /// agent changed is made again. It is removed when the job ends.
    pub fn snapshot_checkout(&self, name: &str) -> Result<PathBuf> {
        let _one = self.checkouts.lock().expect("review checkout mutex");
        self.pin().checkout(name, &self.review.snapshot)
    }

    /// The checkout that gates build and test in: put back to the reviewed
    /// commit, while what git ignores stays.
    pub fn gates_checkout(&self) -> Result<PathBuf> {
        let _one = self.checkouts.lock().expect("review checkout mutex");
        self.pin()
            .checkout_keeping_ignored(GATES_CHECKOUT, &self.review.snapshot)
    }

    /// The name of the lane of a judged part, after its first part.
    pub fn lane(&self, part: &ReviewPart) -> String {
        let mut parts = self.review.parts.iter();
        let first = parts.find(|other| same_track(other, part));
        format!("lane-{}", first.unwrap_or(part).position)
    }

    fn pin(&self) -> Pin<'_> {
        Pin {
            repository: &self.repository,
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

/// The parts in tracks that run side by side, each in its stored order.
fn tracks<'a>(parts: impl Iterator<Item = &'a ReviewPart>) -> Vec<Vec<&'a ReviewPart>> {
    let mut tracks: Vec<Vec<&ReviewPart>> = Vec::new();
    for part in parts {
        match tracks.iter_mut().find(|track| same_track(track[0], part)) {
            Some(track) => track.push(part),
            None => tracks.push(vec![part]),
        }
    }
    tracks
}

/// Commands and gates share one track, commands first: a gate is told what
/// they found, and they do not load the machine at once. Judged parts run one
/// after another within their lane, which the reviewer and the checks name.
fn same_track(one: &ReviewPart, other: &ReviewPart) -> bool {
    let lane = |part: &ReviewPart| {
        let judged = part.kind == PartKind::Judged;
        judged.then(|| (part.checks.clone(), part.reviewer.clone()))
    };
    lane(one) == lane(other)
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
