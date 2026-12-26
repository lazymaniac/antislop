use super::comment_helpers::{CommentContext, comment_context};
use super::unanswered::PendingOrchestration;
use crate::lean::prompt_context::SessionContext;
use crate::lean::store::RetainedHistory;
use crate::lean::*;

pub(super) struct RequestContext {
    pub answered: u64,
    pub full: AskedMessages,
    pub resumed: AskedMessages,
    /// A recorded reframing tells a fresh session what came before.
    handed_off: bool,
}

/// What a turn continues instead of the conversation's last answered turn.
#[derive(Default)]
pub(super) struct Origin<'a> {
    /// The recorded reframing a fresh session starts from.
    pub handoff: Option<&'a serde_json::Value>,
    /// The parked turn of an earlier daemon whose answer is applied.
    pub recovered: Option<&'a str>,
}

impl Origin<'_> {
    fn boundary(&self) -> Option<u64> {
        self.handoff?["source_boundary"].as_u64()
    }
}

pub(super) struct AskedMessages {
    pub messages: Vec<Message>,
    pub comments: CommentContext,
}

pub(super) struct SessionRequest<'a> {
    pub asked: &'a [Message],
    pub comments: &'a CommentContext,
    pub retained_history: RetainedHistory,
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
        let since = boundary.unwrap_or(answered);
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
            handed_off: boundary.is_some(),
        })
    }

    pub(super) fn for_session(
        &self,
        core: &Core,
        conversation: &str,
        session: SessionContext,
    ) -> Result<SessionRequest<'_>> {
        let (asked, retained_history) = if session.fresh() && !self.handed_off {
            let history = core.store.retained_history(conversation, self.answered)?;
            (&self.full, history)
        } else {
            (&self.resumed, RetainedHistory::default())
        };
        Ok(SessionRequest {
            asked: &asked.messages,
            comments: &asked.comments,
            retained_history,
        })
    }
}

#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod tests;
