//! Checks the findings of a fix session that ended, each again with the check
//! that found it. What waits is read from the stored state, so a restart loses
//! nothing. A recheck holds the review slot of the original review.

mod confirm;
mod outcome;

use super::job::announce_progress;
use super::slot::Slot;
use crate::lean::code_review::{Outcome, Pin};
use crate::lean::store::{CodeReview, FixEnd, FixStep};
use crate::lean::*;
use outcome::Shared;

const CHECKOUT: &str = "recheck";

struct Recheck {
    slot: Slot,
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
        let failed = |error: Error| {
            eprintln!("antislop: could not check fixed findings again: {error}");
        };
        match self.store.fixes_awaiting_outcome() {
            Ok(waiting) => {
                for (session, review) in waiting {
                    let _ = self.start_recheck(&session, &review).map_err(failed);
                }
            }
            Err(error) => failed(error),
        }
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
        if !self.state.join("stopped").exists() {
            self.note_fix_step(session, FixStep::Cancelled);
        }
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

    fn start_recheck(self: &Arc<Self>, session: &str, review: &str) -> Result<()> {
        let Some(end) = self.fix_end(session)? else {
            return Ok(());
        };
        // An older end says nothing about a plan that came after it.
        let newest = self.store.latest_plan(session)?;
        if newest.first().is_some_and(|task| task.plan_id == end.plan) {
            self.advance_fix_session(session, FixStep::Ended)?;
        }
        let findings = self.store.awaiting_recheck(session)?;
        if findings.is_empty() {
            return Ok(());
        }
        let conversation = self.store.review_head(review)?.conversation;
        // While the slot is taken the findings stay `checking`.
        let Ok(slot) = self.reserve_code_review(&conversation, review) else {
            return Ok(());
        };
        let recheck = Recheck::new(slot, session, end)?;
        std::thread::spawn(move || recheck.run(&findings));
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

impl Recheck {
    fn new(slot: Slot, session: &str, end: FixEnd) -> Result<Self> {
        let review = slot.core.stored_code_review(&slot.conversation)?;
        let project = slot.core.code_review_project(&slot.conversation)?;
        Ok(Self {
            session: session.to_owned(),
            slot,
            end,
            review,
            project,
        })
    }

    fn run(self, findings: &[String]) {
        let fix = self.fix().map_err(|error| error.to_string());
        let mut shared = Shared::of(findings);
        for id in findings {
            let outcome = kept(&fix).and_then(|fix| self.outcome(fix, &mut shared, id));
            // A stop is no failure of the recheck: the rest stays `checking`.
            if self.slot.cancel.load(Ordering::SeqCst) {
                break;
            }
            let failed = |error: Error| (Outcome::Left, error.to_string());
            self.report(self.settle(id, outcome.unwrap_or_else(failed)));
        }
        self.report(self.pin().remove_named_checkout(CHECKOUT));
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

    fn settle(&self, id: &str, (outcome, note): (Outcome, String)) -> Result<()> {
        let core = &self.slot.core;
        core.store
            .conclude_recheck(&self.session, id, (outcome, &note))?;
        announce_progress(core, &self.review.id)
    }

    fn pin(&self) -> Pin<'_> {
        Pin {
            repository: &self.project,
            state: &self.slot.core.state,
            review: &self.review.id,
        }
    }

    fn report(&self, outcome: Result<()>) {
        if let Err(error) = outcome {
            let text = format!("code review: {error}");
            self.slot.core.notice(&self.slot.conversation, &text);
        }
    }
}

/// A result that several findings share, with its failure for each of them.
fn kept<T>(result: &std::result::Result<T, String>) -> Result<&T> {
    let failed = |reason: &String| Error::Invalid(reason.clone());
    result.as_ref().map_err(failed)
}
