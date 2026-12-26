//! The review the user asks for: a job the runtime owns. It adds no message,
//! wakes no orchestrator and holds the session's review slot while it runs.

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
#[cfg(test)]
mod tests;

use crate::lean::code_review::{Pin, Private, Resolved, Scope};
use crate::lean::store::{CodeReview, PartChange, PartState, ReviewPart, ReviewState};
use crate::lean::*;
use job::{Dispatch, Job, runners};
use slot::Slot;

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
    pub fn stop_code_review(&self, review: &str) -> Result<()> {
        let jobs = self.activity.code_reviews.lock();
        let jobs = jobs.expect("code reviews mutex");
        let idle = || Error::Invalid("this code review is not running".into());
        jobs.get(review)
            .ok_or_else(idle)?
            .store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Runs what a review is missing; finished parts are not run again. In a
    /// paused session it lifts the pause, unless that would start more than
    /// this review.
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
        let slot = self.reserve_code_review(conversation, &review.id)?;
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
            // A job that waits for the pause goes on by itself once it is lifted.
            if self.has_live_code_review_job(review) {
                return self.store.set_paused(&conversation, false);
            }
        }
        let slot = self.reserve_code_review(&conversation, review)?;
        let found = self.stored_code_review(&conversation)?;
        let missing = missing_work(&found);
        // With no part left, a review that was cut off before its end was
        // saved still has to be concluded.
        let unfinished = !missing.is_empty() || found.state != ReviewState::Complete;
        require(unfinished, "nothing is missing")?;
        let repository = self.pin_reviewed_commit(&conversation, &found)?;
        if paused {
            self.store.set_paused(&conversation, false)?;
        }
        self.reopen_code_review(review, &missing)?;
        self.launch_code_review(slot, repository, dispatch)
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
        require(
            !self.store.paused(conversation)?,
            "the session is paused; continue it before starting a code review",
        )?;
        require(
            self.store.code_review(conversation)?.is_none(),
            "this session already holds a code review",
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
            self.store
                .set_code_review_part(review, part.position, &pending)?;
        }
        self.store
            .set_code_review_state(review, ReviewState::Running, None)
    }

    fn launch_code_review(
        self: &Arc<Self>,
        slot: Slot,
        repository: PathBuf,
        dispatch: Dispatch,
    ) -> Result<()> {
        let found = self.stored_code_review(&slot.conversation);
        let found = found.inspect_err(|error| self.abandon_code_review(&slot, error))?;
        let missing = missing_work(&found);
        let job = Job::new(slot, found, repository, dispatch);
        std::thread::spawn(move || job.run(missing));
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

    fn code_review_project(&self, conversation: &str) -> Result<PathBuf> {
        Ok(PathBuf::from(
            self.store.conversation(conversation)?.project,
        ))
    }
}

/// What continuing a review runs: every part that has no result, because it
/// has not run or was stopped, failed or could not run. Nothing else decides
/// what is missing.
fn missing_work(review: &CodeReview) -> Vec<ReviewPart> {
    let parts = review.parts.iter();
    let missing = parts.filter(|part| part.state != PartState::Done);
    missing.cloned().collect()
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
