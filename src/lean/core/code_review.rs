//! The review the user asks for: a job the runtime owns. It adds no message,
//! wakes no orchestrator and holds the session's review slot while it runs.

mod job;
mod layout;
mod size;
mod slot;
#[cfg(test)]
mod tests;

use crate::lean::code_review::{Pin, Resolved, Scope};
use crate::lean::store::{CodeReview, PartChange, PartState, ReviewPart, ReviewState};
use crate::lean::*;
use job::{Dispatch, Job, awaiting_runners};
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
        self.start_code_review_with(conversation, scope, resolved, awaiting_runners())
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

    /// Runs what a review is missing; finished parts are not run again.
    pub fn continue_code_review(self: &Arc<Self>, review: &str) -> Result<()> {
        self.continue_code_review_with(review, awaiting_runners())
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
        require(
            self.store.code_review(conversation)?.is_none(),
            "this session already holds a code review",
        )?;
        let project = self.code_review_project(conversation)?;
        let pin = Pin {
            project: &project,
            state: &self.state,
            review: &review.id,
        };
        hold_commit(&pin, &review.snapshot)?;
        if let Err(error) = self.store.create_code_review(conversation, &review) {
            pin.release()?;
            return Err(error);
        }
        self.launch_code_review(slot, project, dispatch)?;
        Ok(review.id)
    }

    fn continue_code_review_with(self: &Arc<Self>, review: &str, dispatch: Dispatch) -> Result<()> {
        let conversation = self.store.review_head(review)?.conversation;
        let slot = self.reserve_code_review(&conversation, review)?;
        let found = self.stored_code_review(&conversation)?;
        let missing = missing_work(&found);
        require(!missing.is_empty(), "nothing is missing")?;
        let project = self.code_review_project(&conversation)?;
        let pin = Pin {
            project: &project,
            state: &self.state,
            review,
        };
        hold_commit(&pin, &found.snapshot)?;
        self.reopen_code_review(review, &missing)?;
        self.launch_code_review(slot, project, dispatch)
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
        project: PathBuf,
        dispatch: Dispatch,
    ) -> Result<()> {
        let found = self.stored_code_review(&slot.conversation);
        let found = found.inspect_err(|error| self.abandon_code_review(&slot, error))?;
        let missing = missing_work(&found);
        let job = Job::new(slot, found, project, dispatch);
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

    /// Removes the ref and checkouts of the session's review before its rows go.
    pub(in crate::lean::core) fn release_code_review(&self, conversation: &str) -> Result<()> {
        let Some(review) = self.store.code_review(conversation)? else {
            return Ok(());
        };
        let project = self.code_review_project(conversation)?;
        let pin = Pin {
            project: &project,
            state: &self.state,
            review: &review.id,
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
    let object = format!("{commit}^{{commit}}");
    git::ok(pin.project, &["cat-file", "-e", &object]).map_err(|error| {
        Error::Invalid(format!(
            "the reviewed commit {commit} no longer exists; resolve the scope again: {error}"
        ))
    })?;
    pin.keep(commit)
}
