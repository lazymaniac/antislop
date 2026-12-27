//! Checks the findings of a fix session that ended, each again with the check
//! that found it. What waits is read from the stored state, so a restart loses
//! nothing. A recheck holds the review slot of the original review: as a track
//! of its running job, or else in a job of its own.

mod confirm;
mod outcome;
mod track;

use super::job::announce_progress;
use super::slot::Slot;
use crate::lean::code_review::{Outcome, Pin};
use crate::lean::store::{CodeReview, FixEnd, FixStep, Rechecked};
use crate::lean::*;
use outcome::Shared;
use std::collections::HashSet;

pub(super) const CHECKOUT: &str = "recheck";

struct Recheck<'a> {
    slot: &'a Slot,
    session: String,
    end: FixEnd,
    /// The review as the recheck found it: what to check and how.
    review: CodeReview,
    project: PathBuf,
}

/// The result of a fix session, as it is checked.
struct Fix {
    branch: String,
    commit: String,
    /// The commit the fix started from.
    base: String,
}

impl Core {
    /// Starts every recheck that waits and can run now.
    pub(in crate::lean) fn recheck_ended_fixes(self: &Arc<Self>) {
        self.note_ended_fixes();
        let started = self.store.reviews_awaiting_recheck().map(|waiting| {
            for (conversation, review) in waiting {
                log_unchecked(self.start_rechecks(&conversation, &review));
            }
        });
        log_unchecked(started);
    }

    /// Lets the findings of every fix session that has ended wait to be checked
    /// again.
    pub(in crate::lean) fn note_ended_fixes(&self) {
        let noted = self.store.fixes_awaiting_outcome().map(|fixes| {
            for (session, _) in fixes {
                log_unchecked(self.note_ended_fix(&session));
            }
        });
        log_unchecked(noted);
    }

    /// Takes a step with the findings of `session`, if it is a fix session, and
    /// says so on their review. What fails is shown in the session.
    pub(in crate::lean) fn note_fix_step(&self, session: &str, step: FixStep) {
        if let Err(error) = self.advance_fix_session(session, step) {
            self.notice(session, &format!("code review: {error}"));
        }
    }

    /// Releases the findings of a cancelled fix session. A forced shutdown
    /// cancels every session, which is no cancel of the user.
    pub(in crate::lean) fn release_cancelled_fix(&self, session: &str) {
        if !self.shutting_down() {
            self.note_fix_step(session, FixStep::Cancelled);
        }
    }

    fn shutting_down(&self) -> bool {
        self.state.join("stopped").exists()
    }

    /// Says on a review that a deletion released findings of it. The session is
    /// gone already, so a failure to say so refuses nothing.
    pub(in crate::lean) fn announce_released_findings(&self, review: &str) {
        if let Err(error) = announce_progress(self, review) {
            eprintln!("antislop: could not announce released findings: {error}");
        }
    }

    fn advance_fix_session(&self, session: &str, step: FixStep) -> Result<()> {
        if let Some(review) = self.store.advance_fix(session, step)? {
            announce_progress(self, &review)?;
        }
        Ok(())
    }

    fn note_ended_fix(&self, session: &str) -> Result<()> {
        let Some(end) = self.fix_end(session)? else {
            return Ok(());
        };
        // An older end says nothing about a plan that came after it.
        let newest = self.store.latest_plan(session)?;
        if newest.first().is_some_and(|task| task.plan_id == end.plan) {
            self.advance_fix_session(session, FixStep::Ended)?;
        }
        Ok(())
    }

    /// Starts a job for the waiting rechecks of a review. While its session is
    /// paused or its slot is taken, the findings stay `checking`.
    fn start_rechecks(self: &Arc<Self>, conversation: &str, review: &str) -> Result<()> {
        if self.store.paused(conversation)? || self.next_batch(review, &HashSet::new())?.is_none() {
            return Ok(());
        }
        if let Ok(slot) = self.reserve_code_review(conversation, review) {
            slot.track_rechecks();
        }
        Ok(())
    }

    /// Whether a fix session has ended, and where.
    fn fix_end(&self, session: &str) -> Result<Option<FixEnd>> {
        let Some(end) = self.store.last_fix_end(session)? else {
            return Ok(None);
        };
        let revision_waits =
            end.result.is_none() && self.store.pending_scope_revision(&end.plan)?.is_some();
        Ok((!revision_waits).then_some(end))
    }
}

fn log_unchecked(outcome: Result<()>) {
    if let Err(error) = outcome {
        eprintln!("antislop: could not check fixed findings again: {error}");
    }
}

impl<'a> Recheck<'a> {
    fn new(slot: &'a Slot, session: String, end: FixEnd) -> Result<Self> {
        let review = slot.core.stored_code_review(&slot.conversation)?;
        let project = slot.core.code_review_project(&slot.conversation)?;
        Ok(Self {
            session,
            slot,
            end,
            review,
            project,
        })
    }

    /// Returns the findings whose recheck could not be saved.
    fn run(self, findings: &[String]) -> Vec<String> {
        let fix = self.fix().map_err(|error| error.to_string());
        let mut shared = Shared::of(findings);
        let mut unsaved = Vec::new();
        for id in findings {
            if !self.slot.report(self.slot.wait_while_paused()) || self.slot.was_stopped() {
                break;
            }
            let checked = kept(&fix).and_then(|fix| self.outcome(fix, &mut shared, id));
            // A stop is no failure of the recheck: the track says what becomes
            // of the finding.
            if self.slot.was_stopped() {
                break;
            }
            if !self.slot.report(self.settle(id, checked)) {
                unsaved.push(id.clone());
            }
        }
        self.slot.report(self.remove_checkout());
        unsaved
    }

    fn fix(&self) -> Result<Fix> {
        let (branch, commit) = match &self.end.result {
            Some(recorded) => recorded.clone(),
            None => self.session_tip()?,
        };
        Ok(Fix {
            base: self.slot.core.store.fix_base(&self.session)?,
            branch,
            commit,
        })
    }

    /// The branch of a session that records no completion and its commit, with
    /// the result files its checkout still holds.
    fn session_tip(&self) -> Result<(String, String)> {
        let core = &self.slot.core;
        let _integration = core.locks.integration();
        core.preserve_session_result(&self.session)?;
        let missing = || Error::Invalid("the fix session has no branch".into());
        let branch = core.persisted_session_branch(&self.session)?;
        let branch = branch.ok_or_else(missing)?;
        let reference = format!("refs/heads/{branch}");
        let commit = git::ok(&self.project, &["rev-parse", "--verify", &reference])?;
        Ok((branch, commit))
    }

    fn settle(&self, id: &str, checked: Result<(Outcome, String)>) -> Result<()> {
        let core = &self.slot.core;
        let conclude = |end| core.store.conclude_recheck(&self.session, id, end);
        match checked {
            Ok((outcome, note)) => conclude(Rechecked::Answered(outcome, &note))?,
            Err(error) => conclude(Rechecked::Unanswered(&error.to_string()))?,
        }
        announce_progress(core, &self.review.id)
    }

    fn remove_checkout(&self) -> Result<()> {
        let _one = self.slot.checkouts.lock().expect("review checkout mutex");
        self.pin().remove_named_checkout(CHECKOUT)
    }

    fn pin(&self) -> Pin<'_> {
        Pin {
            repository: &self.project,
            state: &self.slot.core.state,
            review: &self.review.id,
        }
    }
}

/// A result that several findings share, with its failure for each of them.
fn kept<T>(result: &std::result::Result<T, String>) -> Result<&T> {
    let failed = |reason: &String| Error::Invalid(reason.clone());
    result.as_ref().map_err(failed)
}
