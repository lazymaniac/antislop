//! The session's review slot, held from admission until the job ends, so that
//! idle, busy, cancel and deletion see the review.

use crate::lean::*;
use std::sync::PoisonError;

pub(super) struct Slot {
    pub core: Arc<Core>,
    pub conversation: String,
    pub review: String,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let activity = &self.core.activity;
        let jobs = activity.code_reviews.lock();
        jobs.unwrap_or_else(PoisonError::into_inner)
            .remove(&self.review);
        let reviews = activity.reviews.lock();
        reviews
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.conversation);
    }
}

impl Core {
    /// Takes the review slot, or says why no review can run here now.
    pub(super) fn reserve_code_review(
        self: &Arc<Self>,
        conversation: &str,
        review: &str,
    ) -> Result<Slot> {
        let plans_before_lifecycle = self.activity.plans.lock().expect("plans mutex");
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_no_other_work(conversation, &plans_before_lifecycle)?;
        let cancel = self.reserve_review(conversation)?;
        self.register_code_review(review, &cancel);
        Ok(Slot {
            cancel,
            core: self.clone(),
            conversation: conversation.to_owned(),
            review: review.to_owned(),
        })
    }

    /// Whether the job of this review runs and was not told to stop.
    pub(super) fn has_live_code_review_job(&self, review: &str) -> bool {
        let jobs = self.activity.code_reviews.lock();
        let jobs = jobs.expect("code reviews mutex");
        jobs.get(review)
            .is_some_and(|stop| !stop.load(Ordering::SeqCst))
    }

    fn require_no_other_work(
        &self,
        conversation: &str,
        plans: &HashMap<String, Arc<AtomicBool>>,
    ) -> Result<()> {
        self.require_accepting()?;
        self.require_not_finishing(conversation)?;
        require(
            !plans.contains_key(conversation),
            "a plan is running in this session",
        )?;
        require(
            !self.activity.agent_review_running(conversation),
            "a review is running in this session",
        )
    }

    fn register_code_review(&self, review: &str, cancel: &Arc<AtomicBool>) {
        let jobs = self.activity.code_reviews.lock();
        let mut jobs = jobs.expect("code reviews mutex");
        jobs.insert(review.to_owned(), cancel.clone());
    }
}
