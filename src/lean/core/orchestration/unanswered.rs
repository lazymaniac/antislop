use crate::lean::prompt_context::SessionContext;
use crate::lean::*;

impl Core {
    /// The next message boundary for the orchestrator or planner.
    pub(in crate::lean) fn unanswered(&self, conversation: &str) -> Result<Option<u64>> {
        // A failed turn counts as handled (the next message asks again); one
        // cut off by a restart does not. A resumed CLI session already saw
        // everything its line of turns delivered, so it is not pasted again.
        let after = match self.store.last_orchestration_turn(conversation)? {
            Some(turn) if turn.status == TurnStatus::Interrupted => {
                let cut_off_fallback = self.store.is_switch_successor(&turn.id)?;
                self.paste_floor(conversation, cut_off_fallback)?
            }
            Some(turn) => turn.upto_message,
            None => 0,
        };
        let pending: Vec<_> = self
            .store
            .orchestration_messages_after(conversation, after)?
            .into_iter()
            .filter(orchestration_input)
            .collect();
        let split = pending.iter().position(|message| {
            message.text.starts_with(COMMENT_PREFIX)
                || planner_handoff(message)
                || message.author == ORCHESTRATOR_EVENT
        });
        let boundary = match split {
            Some(index)
                if index > 0
                    && (pending[index].author == ORCHESTRATOR_EVENT
                        || planner_handoff(&pending[index])
                            && !self.store.workflow(conversation)?.planning()) =>
            {
                pending.get(index - 1)
            }
            Some(index) => pending.get(index),
            None => pending.last(),
        };
        let boundary = boundary.map(|message| message.seq);
        // A recorded reframing continues in a fresh session even when the turn
        // that recorded it covered every message.
        Ok(match self.reframing_handoff_due(conversation)? {
            Some(handoff) => Some(boundary.map_or(handoff, |seq| seq.max(handoff))),
            None => boundary,
        })
    }

    /// The messages a turn up to `upto` is asked, after what was answered.
    pub(in crate::lean) fn asked_since(
        &self,
        conversation: &str,
        answered: u64,
        upto: u64,
    ) -> Result<Vec<Message>> {
        Ok(self
            .store
            .orchestration_messages_after(conversation, answered)?
            .into_iter()
            .filter(|message| orchestration_input(message) && message.seq <= upto)
            .collect())
    }

    /// The history after `after`: the answered messages and every answer. An
    /// answer is recorded after its message, so the answered boundary does not
    /// bound it.
    pub(super) fn handled_since(&self, conversation: &str, after: u64) -> Result<Vec<Message>> {
        let answered = self.store.last_orchestration_answered(conversation)?;
        Ok(self
            .store
            .orchestration_messages_after(conversation, after)?
            .into_iter()
            .filter(|message| !orchestration_input(message) || message.seq <= answered)
            .collect())
    }

    pub(in crate::lean) fn paste_floor(
        &self,
        conversation: &str,
        lacks_history: bool,
    ) -> Result<u64> {
        let answered = self.store.last_orchestration_answered(conversation)?;
        Ok(if lacks_history {
            answered
        } else {
            answered.max(self.session_delivered_floor(conversation)?)
        })
    }

    pub(in crate::lean) fn has_no_earlier_context(
        &self,
        conversation: &str,
        role: &str,
        session: SessionContext,
    ) -> Result<bool> {
        Ok(session.switched || session.fresh() && self.store.fell_back(conversation, role)?)
    }

    /// The lower bound for pasted orchestration messages: everything the
    /// resumable CLI sessions of the orchestration roles already delivered.
    /// Zero while no orchestration session exists, so a fresh session pastes
    /// the full history.
    pub(in crate::lean) fn session_delivered_floor(&self, conversation: &str) -> Result<u64> {
        let mut floor = 0;
        for role in ORCHESTRATION_ROLES {
            floor = floor.max(self.store.last_session_delivered_upto(conversation, role)?);
        }
        Ok(floor)
    }

    /// Drafts, planning replies and plan feedback go to the Planner. Execution
    /// questions and comments on task work stay with the orchestrator.
    pub(in crate::lean) fn planner_owns_turn(&self, conversation: &str, upto: u64) -> Result<bool> {
        let workflow = self.store.workflow(conversation)?;
        if workflow.interviewing() {
            return Ok(false);
        }
        let answered = self.store.last_orchestration_answered(conversation)?;
        let asked = self.asked_since(conversation, answered, upto)?;
        if asked
            .last()
            .is_some_and(|message| message.author == ORCHESTRATOR_EVENT)
        {
            return Ok(false);
        }
        if asked.iter().any(|message| {
            matches!(
                message.author.as_str(),
                REPLAN | PLAN_REVIEWER | REVISION_REVIEWER
            )
        }) || self.planner_decision_answer(conversation, &asked)?
        {
            return Ok(true);
        }
        if includes_comment(&asked) {
            return self.has_plan_feedback(conversation, &asked);
        }
        Ok(workflow.planning())
    }

    pub(super) fn has_plan_feedback(&self, conversation: &str, asked: &[Message]) -> Result<bool> {
        if !includes_comment(asked) {
            return Ok(false);
        }
        Ok(self
            .store
            .comments_for_turn(conversation, asked)?
            .iter()
            .any(|comment| super::comment_helpers::is_plan_target(&comment.target)))
    }

    fn planner_decision_answer(&self, conversation: &str, asked: &[Message]) -> Result<bool> {
        if !asked.iter().any(planner_decision_reply) {
            return Ok(false);
        }
        let Some(question) = self.store.latest_user_decision(conversation)? else {
            return Ok(false);
        };
        let prefix = format!("Interview answer ({})\n", question.id);
        Ok(question.id.starts_with(PLANNER_DECISION_PREFIX)
            && asked
                .iter()
                .any(|message| message.author == "user" && message.text.starts_with(&prefix)))
    }
}

fn planner_handoff(message: &Message) -> bool {
    matches!(
        message.author.as_str(),
        REPLAN | PLAN_REVIEWER | REVISION_REVIEWER
    ) || planner_decision_reply(message)
}

fn planner_decision_reply(message: &Message) -> bool {
    message.author == "user"
        && message
            .text
            .strip_prefix("Interview answer (")
            .is_some_and(|id| id.starts_with(PLANNER_DECISION_PREFIX))
}

fn orchestration_input(message: &Message) -> bool {
    !matches!(
        message.author.as_str(),
        ORCHESTRATOR | PLANNER | PLANNER_DRAFT | PLANNER_BLOCKER
    )
}

/// Whether a message of `asked` is a user comment on the plan.
pub(in crate::lean) fn includes_comment(asked: &[Message]) -> bool {
    asked
        .iter()
        .any(|message| message.text.starts_with(COMMENT_PREFIX))
}
