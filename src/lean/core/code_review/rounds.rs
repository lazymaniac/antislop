//! Fixes the marked findings of a review in rounds: once one fix is done, the
//! next takes the findings that are marked then. What is left is read from the
//! stored marks, so a restart loses nothing.

use super::freshness::is_unfinished;
use super::job::announce_progress;
use crate::lean::code_review::{FixCheck, FixPreview, FixRounds, PreviewedFinding};
use crate::lean::code_review::{fix_token, next_round, recommendation};
use crate::lean::store::{CodeReview, SessionRounds};
use crate::lean::*;
use std::collections::HashSet;

impl Core {
    /// Fixes the marked findings of the session's review in rounds from now on,
    /// or with `None` starts no further round.
    pub fn set_fix_rounds(&self, conversation: &str, rounds: Option<&FixRounds>) -> Result<()> {
        let review = self.stored_code_review_id(conversation)?;
        let Some(rounds) = rounds else {
            return self.end_fix_rounds(&review);
        };
        let first = !self.store.fix_open(conversation)?;
        self.store.set_fix_rounds(&review, rounds, first)?;
        announce_progress(self, &review)
    }

    fn end_fix_rounds(&self, review: &str) -> Result<()> {
        match self.store.end_fix_rounds(review)? {
            true => announce_progress(self, review),
            false => Ok(()),
        }
    }

    /// Takes the next step of every review that is fixed in rounds. A step that
    /// fails ends the rounds and says why.
    pub(in crate::lean) fn advance_fix_rounds(self: &Arc<Self>) {
        let sessions = match self.store.sessions_in_fix_rounds() {
            Ok(sessions) => sessions,
            Err(error) => {
                eprintln!("antislop: could not read the rounds of fixes: {error}");
                return;
            }
        };
        for session in sessions {
            let Err(error) = self.advance_rounds(&session) else {
                continue;
            };
            // What began meanwhile is no failure of the round.
            if !matches!(self.round_may_start(&session), Ok(false)) {
                let text = format!("fixing in rounds stopped: {error}");
                self.end_rounds(&session.conversation, &text);
            }
        }
    }

    pub(super) fn end_cancelled_rounds(&self, conversation: &str) {
        let review = self.store.code_review_id(conversation);
        let ended = review.and_then(|review| match review {
            Some(review) => self.end_fix_rounds(&review),
            None => Ok(()),
        });
        if let Err(error) = ended {
            self.show_review_failure(conversation, &error);
        }
    }

    fn end_rounds(&self, conversation: &str, text: &str) {
        self.end_cancelled_rounds(conversation);
        self.notice(conversation, text);
    }

    fn advance_rounds(self: &Arc<Self>, session: &SessionRounds) -> Result<()> {
        let conversation = session.conversation.as_str();
        if self.require_accepting().is_err() {
            return Ok(());
        }
        if self.store.fix_open(conversation)? {
            if session.rounds.accept_plans
                && let Err(error) = self.accept_round_plan(conversation)
            {
                self.leave_plans_to_the_user(session, &error)?;
            }
            return Ok(());
        }
        match self.round_may_start(session)? {
            true => self.start_round(conversation, &session.rounds),
            false => Ok(()),
        }
    }

    /// Whether the session is free. The round that the user confirmed may put an
    /// end to what the session held then, as any fix does; a later one waits for
    /// what the user began since.
    fn round_may_start(&self, session: &SessionRounds) -> Result<bool> {
        let conversation = session.conversation.as_str();
        if self.store.paused(conversation)? {
            return Ok(false);
        }
        let plans = self.activity.lock_plans();
        if self.require_free_for_fix(conversation, &plans).is_err() {
            return Ok(false);
        }
        drop(plans);
        Ok(session.first || !self.has_goal_of_the_user(conversation)?)
    }

    /// An interview, a question or a plan that is not done.
    fn has_goal_of_the_user(&self, conversation: &str) -> Result<bool> {
        let asked = self.store.open_user_decision(conversation)?.flatten();
        Ok(asked.is_some()
            || self.store.workflow(conversation)?.interviewing()
            || is_unfinished(&self.store.latest_plan(conversation)?))
    }

    fn start_round(self: &Arc<Self>, conversation: &str, rounds: &FixRounds) -> Result<()> {
        let review = self.stored_code_review(conversation)?;
        if self.store.fix_candidates(&review.id)?.is_empty() {
            self.end_rounds(conversation, prompts::ROUNDS_DONE);
            return Ok(());
        }
        match self.preview_fix(conversation)? {
            FixCheck::Blocked(reason) => Err(Error::Invalid(reason)),
            FixCheck::Shown(preview) => self.start_previewed_round(&review, &preview, rounds),
        }
    }

    fn start_previewed_round(
        self: &Arc<Self>,
        review: &CodeReview,
        preview: &FixPreview,
        rounds: &FixRounds,
    ) -> Result<()> {
        let conversation = review.conversation.as_str();
        let _operation = self.operation(conversation)?;
        let project = self.code_review_project(conversation)?;
        let start = self.next_plan_start(conversation, &project)?;
        let marked = self.store.fix_candidates(&review.id)?;
        // A mark or the branch changed since the preview, so look again later.
        if fix_token(&marked, &start.commit) != preview.token {
            return Ok(());
        }
        let Some(round) = next_round(&marked, &preview.findings) else {
            self.end_rounds(conversation, prompts::ROUNDS_LEFT);
            return Ok(());
        };
        let advised = || recommendation(round.iter().copied(), &review.inventory);
        let agents = rounds.agents.clone();
        let agents = agents.or_else(|| Some(advised()?.agents));
        let ids: HashSet<&str> = round.iter().map(|finding| finding.id.as_str()).collect();
        let taken = preview.findings.iter();
        let taken: Vec<&PreviewedFinding> = taken.filter(|one| ids.contains(&*one.id)).collect();
        self.start_fix(review, &start, &taken, agents.unwrap_or_default())?;
        self.store.note_first_round(&review.id)
    }

    /// A plan that could not start would fail again at every look.
    fn leave_plans_to_the_user(&self, session: &SessionRounds, error: &Error) -> Result<()> {
        let asked = FixRounds {
            accept_plans: false,
            ..session.rounds.clone()
        };
        self.set_fix_rounds(&session.conversation, Some(&asked))?;
        let text = format!("The plan of this round waits for you, as the next ones will: {error}");
        self.notice(&session.conversation, &text);
        Ok(())
    }

    /// Accepts the plan of a round in place of the user, once its reviewer
    /// approved it and while the user has no open comment on it.
    fn accept_round_plan(self: &Arc<Self>, conversation: &str) -> Result<()> {
        let Some(plan) = self.store.proposed_plan(conversation)? else {
            return Ok(());
        };
        let waits = !self.store.paused(conversation)?
            && !self.activity.plan_running(conversation)
            && !self.activity.agent_answering(conversation)
            && self.store.is_fix_plan(conversation, &plan)?
            && self.store.plan_published(conversation, &plan)?
            && self.store.plan_review_approved(conversation, &plan)?
            && self.open_plan_comments(conversation, &plan)?.is_empty()
            && self.store.pending_scope_revision(&plan)?.is_none();
        if waits {
            self.activate_reviewed_plan(conversation, &plan)?;
        }
        Ok(())
    }
}
