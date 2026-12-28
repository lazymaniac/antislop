//! The session's review slot, held from admission until the job ends, so that
//! idle, busy, cancel and deletion see the review. The job's threads share it:
//! the track of the rechecks, which gives it up, and one that runs parts.

use crate::lean::code_review::{PLAN_RUNNING, REVIEW_RUNNING};
use crate::lean::*;
use std::ops::Deref;
use std::ptr;
use std::sync::atomic::AtomicU32;
use std::sync::{PoisonError, Weak};
use std::thread;
use std::time::Duration;

/// How often a track looks again while it waits.
pub(super) const WAIT: Duration = Duration::from_millis(200);

pub(in crate::lean::core) struct Slot {
    pub(super) core: Arc<Core>,
    pub(super) conversation: String,
    pub(super) review: String,
    pub(super) cancel: Arc<AtomicBool>,
    /// Held while a track makes or removes a checkout of the review.
    pub(super) checkouts: Mutex<()>,
    /// Set while a thread runs parts of the review.
    parts: AtomicBool,
    /// Set once the track of the rechecks has its thread.
    pub(super) tracked: AtomicBool,
    /// How many reviewers may work at the same time.
    reviewers: AtomicU32,
}

/// The slot as the one thread that runs parts holds it; the job does not end
/// before this is dropped.
pub(super) struct PartsSlot(Arc<Slot>);

impl PartsSlot {
    fn of(slot: Arc<Slot>) -> Self {
        slot.parts.store(true, Ordering::SeqCst);
        Self(slot)
    }
}

impl Deref for PartsSlot {
    type Target = Arc<Slot>;

    fn deref(&self) -> &Arc<Slot> {
        &self.0
    }
}

impl Drop for PartsSlot {
    fn drop(&mut self) {
        self.0.parts.store(false, Ordering::SeqCst);
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let reviews = self.core.activity.reviews.lock();
        self.leave(&mut reviews.unwrap_or_else(PoisonError::into_inner));
    }
}

impl Slot {
    /// Whether the review was stopped; a runner returns as soon as it can.
    pub(super) fn was_stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub(super) fn runs_parts(&self) -> bool {
        self.parts.load(Ordering::SeqCst)
    }

    pub(super) fn reviewers(&self) -> u32 {
        self.reviewers.load(Ordering::SeqCst)
    }

    pub(super) fn seat(&self, reviewers: u32) {
        self.reviewers.store(reviewers, Ordering::SeqCst);
    }

    /// Nothing starts while the session is paused; stopping ends the wait.
    pub(super) fn wait_while_paused(&self) -> Result<()> {
        while !self.was_stopped() && self.core.store.paused(&self.conversation)? {
            thread::sleep(WAIT);
        }
        Ok(())
    }

    /// Gives the slot up unless `waits` says that work is left, and says whether
    /// it did. Both happen under the slot's mutex, so work that arrives
    /// meanwhile is either seen here or finds the slot free.
    pub(super) fn free_unless(&self, waits: impl FnOnce() -> Result<bool>) -> Result<bool> {
        let reviews = self.core.activity.reviews.lock();
        let mut reviews = reviews.unwrap_or_else(PoisonError::into_inner);
        let done = !waits()?;
        if done {
            self.leave(&mut reviews);
        }
        Ok(done)
    }

    /// Shows a failure of the job's own bookkeeping as it is and says whether
    /// there was none.
    pub(super) fn report(&self, outcome: Result<()>) -> bool {
        if let Err(error) = &outcome {
            self.core.show_review_failure(&self.conversation, error);
        }
        outcome.is_ok()
    }

    /// Frees what this job holds; a newer job's entries stay.
    fn leave(&self, reviews: &mut HashMap<String, Arc<AtomicBool>>) {
        let jobs = self.core.activity.code_reviews.lock();
        let mut jobs = jobs.unwrap_or_else(PoisonError::into_inner);
        let own = |job: &Weak<Slot>| ptr::eq(job.as_ptr(), self);
        if jobs.get(&self.review).is_some_and(own) {
            jobs.remove(&self.review);
        }
        let held = reviews.get(&self.conversation);
        if held.is_some_and(|flag| Arc::ptr_eq(flag, &self.cancel)) {
            reviews.remove(&self.conversation);
        }
    }
}

impl Core {
    /// Takes the right to run parts of a review: in the job that only checks
    /// findings, or in a new one.
    pub(super) fn claim_code_review(
        self: &Arc<Self>,
        conversation: &str,
        review: &str,
    ) -> Result<PartsSlot> {
        self.while_admitted(conversation, || match self.join_code_review(review) {
            Some(parts) => Ok(parts),
            None => self.new_slot(conversation, review).map(PartsSlot::of),
        })
    }

    fn join_code_review(&self, review: &str) -> Option<PartsSlot> {
        let job = self.code_review_job(review)?;
        // Under the mutex in which a job gives its slot up.
        let reviews = self.activity.reviews.lock().expect("reviews mutex");
        let flag = reviews.get(&job.conversation);
        let holds = flag.is_some_and(|flag| Arc::ptr_eq(flag, &job.cancel));
        let free = holds && !job.was_stopped() && !job.runs_parts();
        free.then(|| PartsSlot::of(job.clone()))
    }

    /// The job that holds the slot of this review.
    pub(super) fn code_review_job(&self, review: &str) -> Option<Arc<Slot>> {
        let jobs = self.activity.code_reviews.lock();
        let jobs = jobs.expect("code reviews mutex");
        jobs.get(review).and_then(Weak::upgrade)
    }

    /// Takes the review slot, or says why no review can run here now.
    pub(super) fn reserve_code_review(
        self: &Arc<Self>,
        conversation: &str,
        review: &str,
    ) -> Result<Arc<Slot>> {
        self.while_admitted(conversation, || self.new_slot(conversation, review))
    }

    /// Runs `take` if nothing else keeps a review from running here, under the
    /// locks that keep it so.
    fn while_admitted<T>(&self, conversation: &str, take: impl FnOnce() -> Result<T>) -> Result<T> {
        let plans_before_lifecycle = self.activity.plans.lock().expect("plans mutex");
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_no_other_work(conversation, &plans_before_lifecycle)?;
        take()
    }

    /// Refuses while a job holds the slot.
    fn new_slot(self: &Arc<Self>, conversation: &str, review: &str) -> Result<Arc<Slot>> {
        let slot = Arc::new(Slot {
            cancel: self.reserve_review(conversation)?,
            core: self.clone(),
            conversation: conversation.to_owned(),
            review: review.to_owned(),
            checkouts: Mutex::new(()),
            parts: AtomicBool::new(false),
            tracked: AtomicBool::new(false),
            reviewers: AtomicU32::new(1),
        });
        self.register_code_review(&slot);
        Ok(slot)
    }

    fn require_no_other_work(
        &self,
        conversation: &str,
        plans: &HashMap<String, Arc<AtomicBool>>,
    ) -> Result<()> {
        self.require_accepting()?;
        self.require_not_finishing(conversation)?;
        require(!plans.contains_key(conversation), PLAN_RUNNING)?;
        require(
            !self.activity.agent_review_running(conversation),
            REVIEW_RUNNING,
        )
    }

    fn register_code_review(&self, slot: &Arc<Slot>) {
        let jobs = self.activity.code_reviews.lock();
        let mut jobs = jobs.expect("code reviews mutex");
        jobs.insert(slot.review.clone(), Arc::downgrade(slot));
    }
}
