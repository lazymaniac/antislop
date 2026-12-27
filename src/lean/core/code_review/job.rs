//! The parts of a running job: the size part first, then the tracks side by
//! side: one of command and gate parts and one for each lane of judged parts,
//! and at last the summary. Each part is saved as it finishes.

use super::recheck::CHECKOUT as RECHECK_CHECKOUT;
use super::slot::PartsSlot;
use super::{command, judged, size, summary};
use crate::config::ProfileChain;
use crate::lean::code_review::{Pin, measure_sizes};
use crate::lean::code_size::Report;
use crate::lean::store::{CodeReview, PartChange, PartDone, PartKind, PartState};
use crate::lean::store::{ReviewPart, ReviewState};
use crate::lean::*;
use std::sync::{MutexGuard, OnceLock};
use std::thread;

const STOPPED: &str = "stopped by you";
const GATES_CHECKOUT: &str = "gates";

/// Runs one command, gate, judged or summary part. `Ok` finishes the part for good;
/// `Err` says why it could not run and leaves it to be continued.
pub(super) type Dispatch = Arc<dyn Fn(&Job, &ReviewPart) -> Result<PartDone> + Send + Sync>;

/// The job runs the size part itself.
pub(super) fn runners() -> Dispatch {
    Arc::new(|job, part| match part.kind {
        PartKind::Command => command::run(job, part),
        PartKind::Gate | PartKind::Judged => judged::run(job, part),
        PartKind::Summary => summary::run(job, part),
        PartKind::Size => Err(Error::Invalid("no runner for a size part".into())),
    })
}

pub(super) struct Job {
    /// The core, and the flag that a stop sets, for what a runner waits on.
    pub slot: PartsSlot,
    /// The review as the job found it: what to check and how.
    pub review: CodeReview,
    /// Holds the snapshot.
    pub repository: PathBuf,
    dispatch: Dispatch,
    /// Measuring reads the whole snapshot, so the parts share one measurement.
    sizes: OnceLock<Option<Report>>,
    /// The first failure to save a part, as it was raised.
    unsaved: OnceLock<String>,
}

impl Job {
    pub fn new(
        slot: PartsSlot,
        review: CodeReview,
        repository: PathBuf,
        dispatch: Dispatch,
    ) -> Self {
        Self {
            slot,
            review,
            repository,
            dispatch,
            sizes: OnceLock::new(),
            unsaved: OnceLock::new(),
        }
    }

    pub fn run(self, parts: Vec<ReviewPart>) {
        self.report(announce_progress(&self.slot.core, &self.review.id));
        self.parts(&parts);
        self.conclude();
    }

    /// Runs the parts of the review and returns when each track has ended.
    fn parts(&self, parts: &[ReviewPart]) {
        let size = |part: &&ReviewPart| part.kind == PartKind::Size;
        let summary = |part: &&ReviewPart| part.kind == PartKind::Summary;
        self.track(parts.iter().filter(size));
        let others = parts.iter().filter(|part| !size(part) && !summary(part));
        thread::scope(|scope| {
            for track in tracks(others) {
                scope.spawn(|| self.track(track.into_iter()));
            }
        });
        // It tells what all the other parts found.
        self.track(parts.iter().filter(summary));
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
        let _one = self.claim_checkouts()?;
        git::cancelled_by(&self.slot.cancel, || {
            self.pin().checkout(name, &self.review.snapshot)
        })
    }

    /// The checkout that gates build and test in: put back to the reviewed
    /// commit, while what git ignores stays.
    pub fn gates_checkout(&self) -> Result<PathBuf> {
        let _one = self.claim_checkouts()?;
        git::cancelled_by(&self.slot.cancel, || {
            self.pin()
                .checkout_keeping_ignored(GATES_CHECKOUT, &self.review.snapshot)
        })
    }

    /// Waits until no other track changes a checkout. A stopped review makes
    /// none: the lanes in line would keep the daemon busy one after another.
    fn claim_checkouts(&self) -> Result<MutexGuard<'_, ()>> {
        let one = self.slot.checkouts.lock().expect("review checkout mutex");
        require(!self.slot.was_stopped(), "the review was stopped")?;
        Ok(one)
    }

    /// The name of the lane of a judged part, after its first part.
    pub fn lane(&self, part: &ReviewPart) -> String {
        let mut parts = self.review.parts.iter();
        let first = parts.find(|other| same_track(other, part));
        format!("lane-{}", first.unwrap_or(part).position)
    }

    /// The project's directory in `checkout`.
    pub fn at_project_prefix(&self, checkout: &Path) -> Result<PathBuf> {
        Ok(checkout.join(git::project_prefix(&self.repository)?))
    }

    /// Notes on the part which turn of `role` worked on it last and returns why
    /// that gave no result, for a caller that finds none.
    pub fn record_turn(&self, position: u32, role: &str) -> Result<String> {
        let store = &self.slot.core.store;
        let turn = store.last_turn(&self.slot.conversation, role)?;
        let Some(turn) = turn else {
            return Ok(silent_turn_reason(None));
        };
        let change = PartChange {
            state: PartState::Running,
            turn: Some(turn.id),
            reason: None,
        };
        store.set_code_review_part(&self.review.id, position, &change)?;
        Ok(silent_turn_reason(turn.error))
    }

    fn pin(&self) -> Pin<'_> {
        self.slot.core.review_pin(&self.repository, &self.review.id)
    }

    fn track<'a>(&self, parts: impl Iterator<Item = &'a ReviewPart>) {
        for part in parts {
            let resumed = self.slot.wait_while_paused();
            if self.slot.was_stopped() {
                return;
            }
            self.keep_failure(resumed.and_then(|()| self.part(part)));
        }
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
        let saved = outcome.and_then(|done| self.finish(part, done));
        let cut_off_by_stop = saved.is_err() && self.slot.was_stopped();
        if cut_off_by_stop {
            return Ok(());
        }
        let saved = saved.map_err(|error| error.to_string());
        if let Err(reason) = &saved {
            self.set_part(part.position, PartState::Failed, Some(reason.clone()))?;
        }
        if part.kind == PartKind::Summary {
            summary::publish(self, &saved)?;
        }
        announce_progress(&self.slot.core, &self.review.id)
    }

    /// Returns the text of the finished part.
    fn finish(&self, part: &ReviewPart, done: PartDone) -> Result<Option<String>> {
        let store = &self.slot.core.store;
        store.finish_code_review_part(&self.review.id, part.position, &done)?;
        Ok(done.text)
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
    /// A forced stop of the daemon is no stop by the user: the review stays
    /// running, and the next start finds it interrupted.
    fn close_without_checkout(&self) -> Result<()> {
        self.report(self.discard_part_checkouts());
        if self.slot.core.fenced() {
            return Ok(());
        }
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

    /// The checkout of the rechecks stays: their track may be using it.
    fn discard_part_checkouts(&self) -> Result<()> {
        let _one = self.slot.checkouts.lock().expect("review checkout mutex");
        self.pin().discard_checkouts_except(RECHECK_CHECKOUT)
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
        if self.slot.was_stopped() {
            (ReviewState::Stopped, Some(STOPPED.into()))
        } else if unfinished.is_empty() {
            (ReviewState::Complete, None)
        } else {
            (ReviewState::Interrupted, self.unsaved.get().cloned())
        }
    }

    fn report(&self, outcome: Result<()>) {
        self.slot.report(outcome);
    }
}

/// A turn in a session of its own for an agent of the review.
pub(super) fn independent_turn<'a>(
    core: &Core,
    conversation: &'a str,
    role: String,
    cwd: PathBuf,
    reviewer: ResolvedProfile,
) -> TurnSetup<'a> {
    TurnSetup {
        session_policy: SessionPolicy::Independent,
        conversation,
        plan_id: None,
        role,
        profile: Ok(with_fallbacks(core, reviewer)),
        cwd,
        add_dirs: Vec::new(),
        upto_message: 0,
        recovery_origin: None,
        assignment: None,
        review_generation: None,
    }
}

/// The reviewer was fixed at the start of the review. It has the fallbacks of
/// its profile while its work is still routed to it.
fn with_fallbacks(core: &Core, reviewer: ResolvedProfile) -> ProfileChain {
    let config = core.config_snapshot();
    match config.resolve_chain(reviewer.work_kind, reviewer.role) {
        Ok(chain) if chain.primary == reviewer => chain,
        _ => reviewer.into(),
    }
}

/// Why an agent whose turn recorded `error` gave no result.
pub(super) fn silent_turn_reason(error: Option<String>) -> String {
    error.unwrap_or_else(|| "the agent ended its turn without a result".into())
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
