use super::comment_helpers::{CommentContext, comment_context};
use super::unanswered::PendingOrchestration;
use crate::lean::prompt_context::SessionContext;
use crate::lean::*;

pub(super) struct RequestContext {
    pub answered: u64,
    pub full: AskedMessages,
    pub resumed: AskedMessages,
    retained_history: Vec<Message>,
}

pub(super) struct AskedMessages {
    pub messages: Vec<Message>,
    pub comments: CommentContext,
}

pub(super) struct SessionRequest<'a> {
    pub asked: &'a [Message],
    pub comments: &'a CommentContext,
    pub retained_history: &'a [Message],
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
            retained_history: core.retained_history_before(conversation, answered)?,
        })
    }

    pub(super) fn for_session(&self, session: SessionContext) -> SessionRequest<'_> {
        let (asked, retained_history) = if session.fresh() {
            (&self.full, self.retained_history.as_slice())
        } else {
            (&self.resumed, &[][..])
        };
        SessionRequest {
            asked: &asked.messages,
            comments: &asked.comments,
            retained_history,
        }
    }
}
