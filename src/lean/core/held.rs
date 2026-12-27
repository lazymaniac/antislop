//! What a paused session holds back, and starting it again.

use crate::lean::code_review::is_check_or_confirm;
use crate::lean::store::ReviewState;
use crate::lean::*;

/// One kind of work that waits for a paused session to be continued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::lean) enum HeldWork {
    /// A code review the runtime had to interrupt.
    Review(String),
    /// Fixed findings of a review that did not end interrupted, still to check.
    Rechecks,
    /// The accepted plan, interrupted or waiting in its runner.
    Plan(String),
    /// Messages the orchestrator has not answered.
    Messages,
    Mail,
    /// Delivered answers the scheduler has not acted on.
    Answers,
    /// Turns that wait for the pause to be lifted.
    Agents,
}

impl std::fmt::Display for HeldWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Review(_) => f.write_str("an interrupted code review"),
            Self::Rechecks => f.write_str("fixed findings to check again"),
            Self::Plan(plan) => write!(f, "the unfinished plan {plan}"),
            Self::Messages => f.write_str("unanswered messages"),
            Self::Mail => f.write_str("undelivered agent mail"),
            Self::Answers => f.write_str("delivered answers"),
            Self::Agents => f.write_str("waiting agents"),
        }
    }
}

/// Whether a turn of `role` waits while its session is paused.
pub(in crate::lean) fn is_held_by_pause(role: &str) -> bool {
    !ORCHESTRATION_ROLES.contains(&role) && role != PLAN_REVIEWER
}

impl Core {
    /// The work of a session that continuing it starts. The review comes
    /// first: it takes its slot only while no plan or agent review runs.
    pub(in crate::lean) fn held_work(&self, conversation: &str) -> Result<Vec<HeldWork>> {
        let mut held: Vec<HeldWork> = Vec::new();
        held.extend(self.held_review(conversation)?);
        held.extend(self.held_plan(conversation)?);
        if self.unanswered(conversation)?.is_some() {
            held.push(HeldWork::Messages);
        }
        let mail = self.store.pending_mail_conversations()?;
        if mail.iter().any(|pending| pending == conversation) {
            held.push(HeldWork::Mail);
        }
        if self.delivered_answers_pending(conversation)? {
            held.push(HeldWork::Answers);
        }
        if self.has_waiting_turns(conversation)? {
            held.push(HeldWork::Agents);
        }
        Ok(held)
    }

    /// Continuing an interrupted review runs its waiting rechecks as well.
    fn held_review(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let Some(review) = self.store.code_review(conversation)? else {
            return Ok(None);
        };
        if review.state == ReviewState::Interrupted {
            return Ok(Some(HeldWork::Review(review.id)));
        }
        let waiting = self.store.waiting_rechecks(&review.id)?;
        Ok((!waiting.is_empty()).then_some(HeldWork::Rechecks))
    }

    fn held_plan(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let Some(plan) = self.store.accepted_plan(conversation)? else {
            return Ok(None);
        };
        let held =
            self.activity.plan_running(conversation) || self.has_runnable_dependents(&plan)?;
        Ok(held.then_some(HeldWork::Plan(plan)))
    }

    fn has_waiting_turns(&self, conversation: &str) -> Result<bool> {
        let db = self.store.db();
        let mut statement = db.prepare(
            "SELECT DISTINCT role FROM turns WHERE conversation_id=?1 AND status='running'",
        )?;
        let roles = statement.query_map([conversation], |row| row.get::<_, String>(0))?;
        let roles = roles.collect::<std::result::Result<Vec<_>, _>>()?;
        // A review's own check and confirm turns are part of its job, not work
        // that continuing it would start beside it.
        let mut others = roles.iter().filter(|role| !is_check_or_confirm(role));
        Ok(others.any(|role| is_held_by_pause(role)))
    }

    /// Starts the work a paused conversation holds back. Each step is a no-op
    /// when its work already runs.
    pub(in crate::lean) fn resume_held_work(self: &Arc<Self>, conversation: &str) -> Result<()> {
        for work in self.held_work(conversation)? {
            self.resume_work(conversation, work)?;
        }
        Ok(())
    }

    fn resume_work(self: &Arc<Self>, conversation: &str, work: HeldWork) -> Result<()> {
        match work {
            HeldWork::Review(review) => self.resume_code_review(conversation, &review),
            HeldWork::Rechecks => self.recheck_ended_fixes(),
            HeldWork::Plan(plan) => self.maybe_continue_plan(conversation, &plan)?,
            HeldWork::Messages => self.wake(conversation),
            HeldWork::Mail => {
                self.wake(conversation);
                self.resume_agent_reviews(conversation)?;
            }
            HeldWork::Answers => self.resume_delivered_answer(conversation),
            // They go on by themselves once the pause is lifted.
            HeldWork::Agents => {}
        }
        Ok(())
    }

    /// A review that cannot continue says why and leaves the other work alone.
    pub(in crate::lean) fn resume_code_review(self: &Arc<Self>, conversation: &str, review: &str) {
        if let Err(error) = self.continue_code_review(review) {
            let text = format!("could not continue the code review: {error}");
            self.notice(conversation, &text);
        }
    }

    /// Continuing a review alone may lift a pause only when nothing else would
    /// start with it.
    pub(in crate::lean) fn require_only_review_held(&self, conversation: &str) -> Result<()> {
        let held = self.held_work(conversation)?.into_iter();
        let other = held.filter(|work| !matches!(work, HeldWork::Review(_) | HeldWork::Rechecks));
        let other: Vec<String> = other.map(|work| work.to_string()).collect();
        require(
            other.is_empty(),
            &format!(
                "the session is paused and also holds {}; continue the session to resume them \
                 together with the code review",
                other.join(", ")
            ),
        )
    }
}
