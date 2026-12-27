use super::comment_helpers::{CommentContext, comment_context};
use super::unanswered::PendingOrchestration;
use crate::lean::prompt_context::SessionContext;
use crate::lean::store::{InterviewReframingRecord, RetainedHistory};
use crate::lean::*;

pub(super) struct RequestContext {
    pub answered: u64,
    pub full: AskedMessages,
    pub resumed: AskedMessages,
    role: String,
    /// The history before this message is in a completed reframing.
    handled_after: u64,
    /// A recorded reframing tells a fresh session what came before.
    handed_off: bool,
}

/// What a turn continues instead of the conversation's last answered turn.
#[derive(Default)]
pub(super) struct Origin<'a> {
    /// The recorded reframing a fresh session starts from.
    pub reframing: Option<&'a InterviewReframingRecord>,
    /// The parked turn of an earlier daemon whose answer is applied.
    pub recovered: Option<&'a str>,
}

impl Origin<'_> {
    fn boundary(&self) -> Option<u64> {
        self.reframing?.payload["source_boundary"].as_u64()
    }

    fn completed(&self) -> bool {
        self.reframing
            .is_some_and(|record| record.state == "completed")
    }
}

pub(super) struct AskedMessages {
    pub messages: Vec<Message>,
    pub comments: CommentContext,
}

pub(super) struct SessionRequest<'a> {
    pub asked: &'a [Message],
    pub comments: &'a CommentContext,
    /// What a fresh session is told of the conversation before the request.
    pub retained_history: RetainedHistory,
    /// The same for a session that follows a provider switch.
    pub handled: Vec<Message>,
}

impl RequestContext {
    pub(super) fn load(
        core: &Core,
        conversation: &str,
        request: &PendingOrchestration,
        plan: Option<&str>,
        origin: Origin<'_>,
    ) -> Result<Self> {
        let answered = match origin.recovered {
            Some(turn) => core.store.delivered_before_turn(conversation, turn)?,
            None => core.store.last_orchestration_answered(conversation)?,
        };
        let with_comments = |messages: Vec<Message>| -> Result<AskedMessages> {
            let planner = request.role == PLANNER;
            let comments = comment_context(core, conversation, &messages, plan, planner)?;
            Ok(AskedMessages { messages, comments })
        };
        // The handoff's record covers everything up to its boundary; a
        // recovered turn was asked everything after the turn before it.
        let boundary = origin.boundary();
        let completed = origin.completed();
        let since = match boundary {
            Some(boundary) if completed => boundary.max(answered),
            Some(boundary) => boundary,
            None => answered,
        };
        let full = core.asked_since(conversation, since, request.upto)?;
        let resumed = if boundary.is_some() || origin.recovered.is_some() {
            full.clone()
        } else {
            core.asked_of_resumed_session(conversation, answered, request)?
        };
        Ok(Self {
            answered,
            full: with_comments(full)?,
            resumed: with_comments(resumed)?,
            role: request.role.clone(),
            handled_after: boundary.filter(|_| completed).unwrap_or(0),
            handed_off: boundary.is_some() && !completed,
        })
    }

    pub(super) fn for_session(
        &self,
        core: &Core,
        conversation: &str,
        session: SessionContext,
    ) -> Result<SessionRequest<'_>> {
        let told = session.fresh() && !self.handed_off;
        let asked = if told { &self.full } else { &self.resumed };
        let mut request = SessionRequest {
            asked: &asked.messages,
            comments: &asked.comments,
            retained_history: RetainedHistory::default(),
            handled: Vec::new(),
        };
        if !told {
            return Ok(request);
        }
        if core.has_no_earlier_context(conversation, &self.role, session)? {
            request.handled = core.handled_since(conversation, self.handled_after)?;
        } else {
            request.retained_history = core.store.retained_history(conversation, self.answered)?;
        }
        Ok(request)
    }
}

#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod tests;
