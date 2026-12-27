use crate::lean::prompt_context::SessionContext;
use crate::lean::store::CommittedReply;
use crate::lean::*;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::lean) struct PendingOrchestration {
    pub role: String,
    pub upto: u64,
    pub recovery_origin: Option<String>,
    pub assignment: Option<store::WorkflowAssignment>,
}

impl Core {
    pub(in crate::lean) fn pending_orchestration(
        &self,
        conversation: &str,
    ) -> Result<Option<PendingOrchestration>> {
        if let Some(recovery) = self.pending_orchestration_claim(conversation)? {
            return Ok(Some(recovery));
        }
        let Some(upto) = self.unanswered(conversation)? else {
            return Ok(None);
        };
        let role = if self.planner_owns_turn(conversation, upto)? {
            PLANNER
        } else {
            ORCHESTRATOR
        };
        Ok(Some(PendingOrchestration {
            role: role.into(),
            upto,
            recovery_origin: None,
            assignment: None,
        }))
    }

    fn pending_orchestration_claim(
        &self,
        conversation: &str,
    ) -> Result<Option<PendingOrchestration>> {
        for claim in self.store.pending_interruption_claims(conversation)? {
            if claim.owner_kind != "turn" {
                continue;
            }
            let Some(origin) = claim.origin_turn_id.as_deref() else {
                continue;
            };
            let Some(role) = claim.role.as_deref() else {
                continue;
            };
            if !ORCHESTRATION_ROLES.contains(&role) {
                continue;
            }
            let Some(current) = self.store.reconcile_interruption_claim(origin)? else {
                continue;
            };
            if current.disposition != "pending" {
                continue;
            }
            let role = if role == COMMENT_ORCHESTRATOR {
                ORCHESTRATOR
            } else {
                role
            };
            return Ok(Some(PendingOrchestration {
                role: role.into(),
                upto: claim.upto_message.unwrap_or(0).max(0) as u64,
                recovery_origin: Some(origin.into()),
                assignment: self.store.turn_assignment(origin)?,
            }));
        }
        Ok(None)
    }

    pub(in crate::lean) fn apply_committed_replies(
        self: &Arc<Self>,
        conversation: &str,
        cancel: &AtomicBool,
    ) {
        let apply = || -> Result<()> {
            while !self.fenced()
                && let Some(reply) = self.store.committed_reply(conversation)?
            {
                self.apply_committed_reply(conversation, &reply, cancel)
                    .map_err(|error| {
                        Error::Invalid(format!("{} turn {}: {error}", reply.role, reply.turn))
                    })?;
            }
            Ok(())
        };
        if let Err(error) = apply() {
            self.notice(
                conversation,
                &format!("could not apply an interrupted reply: {error}"),
            );
        }
    }

    fn apply_committed_reply(
        self: &Arc<Self>,
        conversation: &str,
        reply: &CommittedReply,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let answer = serde_json::from_str::<turn_result::TurnResult>(&reply.result)?.encode()?;
        if reply.current && reply.role == PLANNER {
            self.apply_planner_receipt(conversation, reply.upto, &answer, cancel)?;
        } else if reply.current {
            self.apply_orchestrator_receipt(conversation, reply.upto, &answer, cancel)?;
        }
        if self.fenced() {
            return Ok(());
        }
        self.store
            .complete_committed_turn(&reply.turn, reply.current)
    }

    /// The next message boundary for the orchestrator or planner.
    pub(in crate::lean) fn unanswered(&self, conversation: &str) -> Result<Option<u64>> {
        // A failed or cancelled turn counts as handled (the next message asks
        // again); one cut off by a restart does not. Keep session_delivered_floor
        // for prompt optimization only, never for eligibility.
        let after = match self.store.last_orchestration_turn(conversation)? {
            Some(turn) if turn.status == TurnStatus::Interrupted => {
                self.store.last_orchestration_answered(conversation)?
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

    pub(in crate::lean) fn asked_of_resumed_session(
        &self,
        conversation: &str,
        answered: u64,
        request: &PendingOrchestration,
    ) -> Result<Vec<Message>> {
        let delivered = self.session_delivered_floor(conversation)?;
        let request_delivery_unconfirmed =
            request.recovery_origin.is_some() || delivered >= request.upto;
        let after = if request_delivery_unconfirmed {
            answered
        } else {
            answered.max(delivered)
        };
        self.asked_since(conversation, after, request.upto)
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
    !ANSWER_AUTHORS.contains(&message.author.as_str())
}

/// Whether a message of `asked` is a user comment on the plan.
pub(in crate::lean) fn includes_comment(asked: &[Message]) -> bool {
    asked
        .iter()
        .any(|message| message.text.starts_with(COMMENT_PREFIX))
}
