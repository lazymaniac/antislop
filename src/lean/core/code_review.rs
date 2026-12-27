//! The review the user asks for: a job the runtime owns. It adds no message,
//! wakes no orchestrator and holds the session's review slot while it runs.
//! The same job checks fixed findings again; it may run nothing else.

mod by_file;
mod command;
mod fix;
mod freshness;
mod gate;
mod job;
mod judged;
mod layout;
mod offer;
mod recheck;
mod repository;
mod requests;
mod restart;
#[cfg(test)]
mod restart_tests;
mod size;
mod slot;
mod summary;
#[cfg(test)]
mod tests;

use crate::lean::code_review::{HOLDS_REVIEW, PAUSED, Pin, Private, Resolved, Scope};
use crate::lean::store::{CodeReview, PartChange, PartKind, PartState, ReviewPart, ReviewState};
use crate::lean::*;
pub use by_file::Wanted;
use job::{Dispatch, Job, announce_progress, runners};
use slot::PartsSlot;
pub(in crate::lean::core) use slot::Slot;

impl Core {
    /// Starts a review of what the user was shown and returns its id. The
    /// parts run in a thread.
    pub fn start_code_review(
        self: &Arc<Self>,
        conversation: &str,
        scope: &Scope,
        resolved: &Resolved,
    ) -> Result<String> {
        self.start_code_review_with(conversation, scope, resolved, runners())
    }

    /// Stops a running review; it is `stopped` once its parts have returned.
    /// Its rechecks end too, also those of a job that runs nothing else.
    pub fn stop_code_review(&self, review: &str) -> Result<()> {
        let idle = || Error::Invalid("this code review is not running".into());
        let job = self.code_review_job(review).ok_or_else(idle)?;
        job.cancel.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Runs what a review is missing; finished parts are not run again, and a
    /// recheck that gave no answer is repeated. In a paused session it lifts
    /// the pause, unless that would start more than this review.
    pub fn continue_code_review(self: &Arc<Self>, review: &str) -> Result<()> {
        self.continue_code_review_with(review, runners())
    }

    fn start_code_review_with(
        self: &Arc<Self>,
        conversation: &str,
        scope: &Scope,
        resolved: &Resolved,
        dispatch: Dispatch,
    ) -> Result<String> {
        let review = layout::new_review(&self.config_snapshot(), scope, resolved)?;
        let slot = self.claim_code_review(conversation, &review.id)?;
        self.require_room_for_a_review(conversation)?;
        let repository = self.snapshot_repository(conversation, &review.snapshot)?;
        let pin = Pin {
            repository: &repository,
            state: &self.state,
            review: &review.id,
        };
        hold_commit(&pin, &review.snapshot)?;
        if let Err(error) = self.store.create_code_review(conversation, &review) {
            pin.release()?;
            return Err(error);
        }
        self.launch_code_review(slot, repository, dispatch)?;
        Ok(review.id)
    }

    fn continue_code_review_with(self: &Arc<Self>, review: &str, dispatch: Dispatch) -> Result<()> {
        let conversation = self.store.review_head(review)?.conversation;
        let paused = self.store.paused(&conversation)?;
        if paused {
            self.require_only_review_held(&conversation)?;
            // Parts that wait for the pause go on by themselves once it is lifted.
            let job = self.code_review_job(review);
            if job.is_some_and(|job| !job.was_stopped() && job.runs_parts()) {
                self.repeat_rechecks(review)?;
                return self.store.set_paused(&conversation, false);
            }
        }
        let slot = self.claim_code_review(&conversation, review)?;
        let parts_left = self.require_missing_work(&conversation)?;
        if paused {
            self.store.set_paused(&conversation, false)?;
        }
        self.repeat_rechecks(review)?;
        let Some((repository, missing)) = parts_left else {
            slot.track_rechecks();
            return Ok(());
        };
        self.reopen_code_review(review, &missing)?;
        self.launch_code_review(slot, repository, dispatch)
    }

    /// Refuses a review with nothing left to do. `None` when only rechecks are
    /// left; otherwise the repository that holds the reviewed commit and the
    /// parts to run.
    fn require_missing_work(
        &self,
        conversation: &str,
    ) -> Result<Option<(PathBuf, Vec<ReviewPart>)>> {
        let found = self.stored_code_review(conversation)?;
        let missing = missing_work(&found);
        // With no part left, a review that was cut off before its end was
        // saved still has to be concluded.
        if !missing.parts.is_empty() || found.state != ReviewState::Complete {
            let repository = self.pin_reviewed_commit(conversation, &found)?;
            return Ok(Some((repository, missing.parts)));
        }
        let rechecks =
            !missing.rechecks.is_empty() || !self.store.waiting_rechecks(&found.id)?.is_empty();
        require(rechecks, "nothing is missing")?;
        Ok(None)
    }

    fn repeat_rechecks(&self, review: &str) -> Result<()> {
        if self.store.repeat_rechecks(review)? {
            announce_progress(self, review)?;
        }
        Ok(())
    }

    /// Returns the repository in which the reviewed commit is now held.
    fn pin_reviewed_commit(&self, conversation: &str, review: &CodeReview) -> Result<PathBuf> {
        let repository = self.snapshot_repository(conversation, &review.snapshot)?;
        let pin = Pin {
            repository: &repository,
            state: &self.state,
            review: &review.id,
        };
        hold_commit(&pin, &review.snapshot)?;
        Ok(repository)
    }

    fn require_room_for_a_review(&self, conversation: &str) -> Result<()> {
        require(!self.store.paused(conversation)?, PAUSED)?;
        require(
            self.store.code_review(conversation)?.is_none(),
            HOLDS_REVIEW,
        )
    }

    /// Makes the missing parts pending again in a running review.
    fn reopen_code_review(&self, review: &str, missing: &[ReviewPart]) -> Result<()> {
        let pending = PartChange {
            state: PartState::Pending,
            turn: None,
            reason: None,
        };
        for part in missing {
            if part.kind == PartKind::Summary {
                self.store.mark_summary_outdated(review)?;
            }
            self.store
                .set_code_review_part(review, part.position, &pending)?;
        }
        self.store
            .set_code_review_state(review, ReviewState::Running, None)
    }

    fn launch_code_review(
        self: &Arc<Self>,
        slot: PartsSlot,
        repository: PathBuf,
        dispatch: Dispatch,
    ) -> Result<()> {
        let found = self.stored_code_review(&slot.conversation);
        let found = found.inspect_err(|error| self.abandon_code_review(&slot, error))?;
        let missing = missing_work(&found).parts;
        let shared = Arc::clone(&slot);
        let job = Job::new(slot, found, repository, dispatch);
        std::thread::spawn(move || job.run(missing));
        shared.track_rechecks();
        Ok(())
    }

    /// A review whose job cannot start must not stay `running`.
    fn abandon_code_review(&self, slot: &Slot, cause: &Error) {
        let reason = cause.to_string();
        let store = &self.store;
        let state = ReviewState::Interrupted;
        let saved = store.set_code_review_state(&slot.review, state, Some(&reason));
        if let Err(error) = saved {
            self.notice(&slot.conversation, &format!("code review: {error}"));
        }
    }

    /// Removes what the session's review holds in the project or in the state
    /// directory before the session's rows go.
    pub(in crate::lean::core) fn release_code_review(&self, conversation: &str) -> Result<()> {
        if let Some(review) = self.store.code_review(conversation)? {
            self.release_pin(conversation, &review.id)?;
        }
        // A private repository takes its ref with it.
        Private::of(&self.state, conversation).discard()
    }

    fn release_pin(&self, conversation: &str, review: &str) -> Result<()> {
        let project = self.code_review_project(conversation)?;
        let pin = Pin {
            repository: &project,
            state: &self.state,
            review,
        };
        if git::is_repository(&project) {
            pin.release()
        } else {
            pin.remove_checkout_directories()
        }
    }

    fn stored_code_review(&self, conversation: &str) -> Result<CodeReview> {
        let missing = || Error::Invalid("this session holds no code review".into());
        self.store.code_review(conversation)?.ok_or_else(missing)
    }

    /// Whether a review asked for in chat is prepared on the review screen
    /// and not planned.
    pub(in crate::lean) fn offers_review_screen(&self, conversation: &str) -> Result<bool> {
        Ok(self.store.team(conversation)? == tasks::Team::CodeReview)
    }

    fn code_review_project(&self, conversation: &str) -> Result<PathBuf> {
        Ok(PathBuf::from(
            self.store.conversation(conversation)?.project,
        ))
    }
}

/// What continuing a review runs.
struct Missing<'a> {
    /// Every part that has no result, because it has not run or was stopped,
    /// failed or could not run, and the summary if one of them has none.
    parts: Vec<ReviewPart>,
    /// The findings whose recheck failed or was stopped.
    rechecks: &'a [String],
}

/// Nothing else decides what is missing. A summary tells what the other parts
/// found, so new results of any of them make it outdated.
fn missing_work(review: &CodeReview) -> Missing<'_> {
    let open = |part: &ReviewPart| part.state != PartState::Done;
    let mut parts = review.parts.iter();
    let outdated = parts.any(|part| part.kind != PartKind::Summary && open(part));
    let parts = review.parts.iter();
    let missing = parts.filter(|part| open(part) || outdated && part.kind == PartKind::Summary);
    Missing {
        parts: missing.cloned().collect(),
        rechecks: &review.unanswered,
    }
}

/// Pins the reviewed commit, which may have been collected since it was shown.
fn hold_commit(pin: &Pin<'_>, commit: &str) -> Result<()> {
    git::require_commit(pin.repository, commit).map_err(|error| {
        Error::Invalid(format!(
            "the reviewed commit {commit} no longer exists; resolve the scope again: {error}"
        ))
    })?;
    pin.keep(commit)
}
