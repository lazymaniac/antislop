use super::comment_helpers::{CommentContext, comment_context};
use super::unanswered::PendingOrchestration;
use crate::lean::prompt_context::SessionContext;
use crate::lean::store::RetainedHistory;
use crate::lean::*;

pub(super) struct RequestContext {
    pub answered: u64,
    pub full: AskedMessages,
    pub resumed: AskedMessages,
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
    ) -> Result<Self> {
        let answered = core.store.last_orchestration_answered(conversation)?;
        let with_comments = |messages: Vec<Message>| -> Result<AskedMessages> {
            let planner = request.role == PLANNER;
            let comments = comment_context(core, conversation, &messages, plan, planner)?;
            Ok(AskedMessages { messages, comments })
        };
        Ok(Self {
            answered,
            full: with_comments(core.asked_since(conversation, answered, request.upto)?)?,
            resumed: with_comments(core.asked_of_resumed_session(
                conversation,
                answered,
                request,
            )?)?,
        })
    }

    pub(super) fn for_session(
        &self,
        core: &Core,
        conversation: &str,
        session: SessionContext,
    ) -> Result<SessionRequest<'_>> {
        let (asked, retained_history) = if session.fresh() {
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
