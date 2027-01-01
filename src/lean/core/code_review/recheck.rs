//! Checks the findings of a fix that ended, each again with the check that found
//! it. What waits is read from the stored state, so a restart loses nothing. A
//! recheck holds the review slot of the original review: as a track of its
//! running job, or else in a job of its own.

mod confirm;
mod outcome;
mod track;

use super::job::announce_progress;
use super::slot::Slot;
use crate::lean::code_review::{Outcome, Pin};
use crate::lean::store::{CodeReview, FixEnd, FixId, FixStep, Rechecked};
use crate::lean::*;
use outcome::Shared;
use std::collections::HashSet;

pub(super) const CHECKOUT: &str = "recheck";

struct Recheck<'a> {
    slot: &'a Slot,
    id: FixId,
    end: FixEnd,
    /// The review as the recheck found it: what to check and how.
    review: CodeReview,
    project: PathBuf,
}

/// The result of a fix, as it is checked.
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

    /// Lets the findings of every fix that has ended wait to be checked again.
    pub(in crate::lean) fn note_ended_fixes(&self) {
        let noted = self.store.fixes_awaiting_outcome().map(|fixes| {
            for fix in fixes {
                log_unchecked(self.note_ended_fix(&fix));
            }
        });
        log_unchecked(noted);
    }

    /// Takes a step with the fix that `plan` belongs to, if it is one. What
    /// fails is shown in the session.
    pub(in crate::lean) fn note_fix_plan(&self, session: &str, plan: &str, step: FixStep) {
        match self.store.is_fix_plan(session, plan) {
            Ok(true) => self.note_fix_step(session, step),
            Ok(false) => {}
            Err(error) => self.show_review_failure(session, &error),
        }
    }

    /// Releases the findings of the fix a cancelled session works on and starts
    /// no further round. A forced shutdown cancels every session, which is no
    /// cancel of the user.
    pub(in crate::lean) fn release_cancelled_fix(&self, session: &str) {
        if !self.fenced() {
            self.end_cancelled_rounds(session);
            self.note_fix_step(session, FixStep::Cancelled);
        }
    }

    fn note_fix_step(&self, session: &str, step: FixStep) {
        let noted = self.store.advance_fix(session, step);
        if let Err(error) = noted.and_then(|review| self.announce_changed(review)) {
            self.show_review_failure(session, &error);
        }
    }

    /// Says on a review that a deletion released findings of it. The session is
    /// gone already, so a failure to say so refuses nothing.
    pub(in crate::lean) fn announce_released_findings(&self, review: &str) {
        if let Err(error) = announce_progress(self, review) {
            eprintln!("antislop: could not announce released findings: {error}");
        }
    }

    fn announce_changed(&self, review: Option<String>) -> Result<()> {
        review.map_or(Ok(()), |review| announce_progress(self, &review))
    }

    fn note_ended_fix(&self, fix: &FixId) -> Result<()> {
        // An older end says nothing about a plan that came after it.
        match self.fix_end(fix)? {
            Some(end) if !end.superseded => self.announce_changed(self.store.end_fix(fix)?),
            _ => Ok(()),
        }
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

    /// Whether a fix has ended, and where.
    fn fix_end(&self, fix: &FixId) -> Result<Option<FixEnd>> {
        let Some(end) = self.store.last_fix_end(fix)? else {
            return self.fix_end_beside_review(fix);
        };
        let revision_waits =
            end.result.is_none() && self.store.pending_scope_revision(&end.plan)?.is_some();
        Ok((!revision_waits).then_some(end))
    }

    /// Where a fix ended whose session is completed only once its review is
    /// done. Its findings are checked next to the review, not after it.
    fn fix_end_beside_review(&self, fix: &FixId) -> Result<Option<FixEnd>> {
        if !self.activity.review_running(&fix.session) {
            return Ok(None);
        }
        let conversation = self.store.conversation(&fix.session)?;
        let Some((plan, _)) = self.pending_session_completion(&conversation)? else {
            return Ok(None);
        };
        let ended = self.store.is_fix_plan(&fix.session, &plan)?
            && self.final_audit_current(&fix.session, &plan)?;
        Ok(ended.then_some(FixEnd {
            plan,
            superseded: false,
            result: None,
        }))
    }
}

fn log_unchecked(outcome: Result<()>) {
    if let Err(error) = outcome {
        eprintln!("antislop: could not check fixed findings again: {error}");
    }
}

impl<'a> Recheck<'a> {
    fn new(slot: &'a Slot, id: FixId, end: FixEnd) -> Result<Self> {
        let review = slot.core.stored_code_review(&slot.conversation)?;
        let project = slot.core.code_review_project(&slot.conversation)?;
        Ok(Self {
            id,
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
            base: self.slot.core.store.fix_base(&self.id)?,
            branch,
            commit,
        })
    }

    /// The branch of a session that records no completion and its commit, with
    /// the result files its checkout still holds.
    fn session_tip(&self) -> Result<(String, String)> {
        let core = &self.slot.core;
        let _integration = core.locks.integration();
        core.preserve_session_result(&self.id.session)?;
        let missing = || Error::Invalid("the session of the fix has no branch".into());
        let branch = core.persisted_session_branch(&self.id.session)?;
        let branch = branch.ok_or_else(missing)?;
        let reference = format!("refs/heads/{branch}");
        let commit = git::ok(&self.project, &["rev-parse", "--verify", &reference])?;
        Ok((branch, commit))
    }

    fn settle(&self, id: &str, checked: Result<(Outcome, String)>) -> Result<()> {
        let core = &self.slot.core;
        let conclude = |end| core.store.conclude_recheck(&self.id, id, end);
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
        self.slot.core.review_pin(&self.project, &self.review.id)
    }
}

/// A result that several findings share, with its failure for each of them.
fn kept<T>(result: &std::result::Result<T, String>) -> Result<&T> {
    let failed = |reason: &String| Error::Invalid(reason.clone());
    result.as_ref().map_err(failed)
}
