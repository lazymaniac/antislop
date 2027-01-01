use super::ConversationRequest;

/// The conversation, idempotency id and kind of a request that carries one.
type Identified<'a> = (&'a String, &'a Option<String>, &'static str);

impl ConversationRequest {
    /// The conversation, idempotency id and kind of a state-changing request
    /// the client may safely retry.
    pub(in crate::lean::daemon) fn operation(&self) -> Option<(&str, &str, &'static str)> {
        let (conversation, operation_id, kind) = self
            .message_operation()
            .or_else(|| self.work_operation())
            .or_else(|| self.review_operation())
            .or_else(|| self.finding_operation())?;
        Some((conversation, operation_id.as_deref()?, kind))
    }

    fn message_operation(&self) -> Option<Identified<'_>> {
        Some(match self {
            Self::Send {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "send"),
            Self::Reject {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "reject"),
            Self::ReviewComments {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "review_comments"),
            Self::ChangeTask {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "change_task"),
            Self::AnswerApproval {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "answer_approval"),
            _ => return None,
        })
    }

    fn work_operation(&self) -> Option<Identified<'_>> {
        Some(match self {
            Self::Resume {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "resume"),
            Self::RestartOrchestrator {
                conversation,
                operation_id,
            } => (conversation, operation_id, "restart_orchestrator"),
            Self::Cancel {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "cancel"),
            Self::RevisePlan {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "revise_plan"),
            Self::AnswerReviewOffer {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "answer_review_offer"),
            _ => return None,
        })
    }

    fn review_operation(&self) -> Option<Identified<'_>> {
        Some(match self {
            Self::StartCodeReview {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "start_code_review"),
            Self::StopCodeReview {
                conversation,
                operation_id,
            } => (conversation, operation_id, "stop_code_review"),
            Self::ContinueCodeReview {
                conversation,
                operation_id,
            } => (conversation, operation_id, "continue_code_review"),
            Self::RestartReviewAgent {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "restart_review_agent"),
            Self::ChooseForCodeReview {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "choose_for_code_review"),
            _ => return None,
        })
    }

    fn finding_operation(&self) -> Option<Identified<'_>> {
        Some(match self {
            Self::FixFindings {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "fix_findings"),
            Self::SetFixRounds {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "set_fix_rounds"),
            Self::MarkFindings {
                conversation,
                operation_id,
                ..
            } => (conversation, operation_id, "mark_findings"),
            _ => return None,
        })
    }
}
