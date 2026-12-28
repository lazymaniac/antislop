//! What a paused session holds back, and starting it again.

use crate::lean::code_review::is_review_agent;
use crate::lean::core::review::recovery::is_resumed_review;
use crate::lean::store::ReviewState;
use crate::lean::*;
use std::fmt;

/// One kind of work that waits for a paused session to be continued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::lean) enum HeldWork {
    /// A code review the runtime had to interrupt.
    Review(String),
    /// Fixed findings of a review that did not end interrupted, still to check.
    Rechecks,
    /// Reviews of a plan, a change or an audit that a stop cut off.
    AgentReviews,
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

impl fmt::Display for HeldWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Review(_) => f.write_str("an interrupted code review"),
            Self::Rechecks => f.write_str("fixed findings to check again"),
            Self::AgentReviews => f.write_str("an interrupted review"),
            Self::Plan(plan) => write!(f, "the unfinished plan {plan}"),
            Self::Messages => f.write_str("unanswered messages"),
            Self::Mail => f.write_str("undelivered agent mail"),
            Self::Answers => f.write_str("delivered answers"),
            Self::Agents => f.write_str("waiting agents"),
        }
    }
}

type Find = fn(&Core, &str) -> Result<Option<HeldWork>>;

/// In the order in which continuing starts it. The code review comes first: it
/// takes its slot only while no plan or agent review runs.
const REVIEWS_AND_PLAN: [Find; 3] = [Core::held_review, Core::held_agent_reviews, Core::held_plan];
const REQUESTS: [Find; 4] = [
    Core::held_messages,
    Core::held_mail,
    Core::held_answers,
    Core::held_turns,
];

/// Whether a turn of `role` waits while its session is paused.
pub(in crate::lean) fn is_held_by_pause(role: &str) -> bool {
    !ORCHESTRATION_ROLES.contains(&role) && role != PLAN_REVIEWER
}

impl Core {
    /// The work of a session that continuing it starts.
    pub(in crate::lean) fn held_work(&self, conversation: &str) -> Result<Vec<HeldWork>> {
        let finds = REVIEWS_AND_PLAN.iter().chain(&REQUESTS);
        let held = finds.filter_map(|find| find(self, conversation).transpose());
        held.collect()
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

    fn held_agent_reviews(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let claims = self.store.pending_interruption_claims(conversation)?;
        let held = claims.iter().any(is_resumed_review);
        Ok(held.then_some(HeldWork::AgentReviews))
    }

    fn held_plan(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let Some(plan) = self.store.accepted_plan(conversation)? else {
            return Ok(None);
        };
        let held = self.activity.plan_running(conversation)
            || self.has_continuable_work(conversation, &plan)?;
        Ok(held.then_some(HeldWork::Plan(plan)))
    }

    fn held_messages(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let held = self.pending_orchestration(conversation)?.is_some()
            || self.store.committed_reply(conversation)?.is_some();
        Ok(held.then_some(HeldWork::Messages))
    }

    fn held_mail(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let mail = self.store.pending_mail_conversations()?;
        let held = mail.iter().any(|pending| pending == conversation);
        Ok(held.then_some(HeldWork::Mail))
    }

    fn held_answers(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let held = self.delivered_answers_pending(conversation)?;
        Ok(held.then_some(HeldWork::Answers))
    }

    fn held_turns(&self, conversation: &str) -> Result<Option<HeldWork>> {
        let db = self.store.db();
        let mut statement = db.prepare(
            "SELECT DISTINCT role FROM turns WHERE conversation_id=?1 AND status='running'",
        )?;
        let roles = statement.query_map([conversation], |row| row.get::<_, String>(0))?;
        let roles = roles.collect::<std::result::Result<Vec<_>, _>>()?;
        // A review's own agent turns are part of its job, not work
        // that continuing it would start beside it.
        let mut others = roles.iter().filter(|role| !is_review_agent(role));
        let held = others.any(|role| is_held_by_pause(role));
        Ok(held.then_some(HeldWork::Agents))
    }

    /// Starts the work a paused conversation holds back. Each step is a no-op
    /// when its work already runs.
    pub(in crate::lean) fn resume_held_work(self: &Arc<Self>, conversation: &str) -> Result<()> {
        let _restarting = self.locks.restarting.lock().expect("restart mutex");
        self.resume_found(conversation, &REVIEWS_AND_PLAN)?;
        if let Some(plan) = self.store.accepted_plan(conversation)?
            && self.held_plan(conversation)?.is_none()
        {
            // No runner will start to find the plan blocked.
            self.drop_blocked_audit(conversation, &self.store.plan(&plan)?);
        }
        self.resume_found(conversation, &REQUESTS)
    }

    fn resume_found(self: &Arc<Self>, conversation: &str, finds: &[Find]) -> Result<()> {
        for find in finds {
            if let Some(work) = find(self, conversation)? {
                self.resume_work(conversation, work)?;
            }
        }
        Ok(())
    }

    fn resume_work(self: &Arc<Self>, conversation: &str, work: HeldWork) -> Result<()> {
        match work {
            HeldWork::Review(review) => self.resume_code_review(conversation, &review),
            HeldWork::Rechecks => self.recheck_ended_fixes(),
            HeldWork::AgentReviews => self.resume_interrupted_reviews(conversation)?,
            HeldWork::Plan(plan) => {
                self.continue_interrupted_plan(conversation, &plan, || {
                    self.has_continuable_work(conversation, &plan)
                })?;
            }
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
