use crate::lean::*;

/// What an agent that writes plans answered: its words and the plan it
/// submitted, if any.
pub(in crate::lean) struct PlanAnswer<'a> {
    pub(in crate::lean) keep: &'a [String],
    pub(in crate::lean) conversation: &'a str,
    pub(in crate::lean) project: &'a Path,
    pub(in crate::lean) config: &'a Config,
    pub(in crate::lean) text: &'a str,
    pub(in crate::lean) scope: Option<String>,
    pub(in crate::lean) plan: Result<Vec<TaskContract>>,
    pub(in crate::lean) addressed: Option<&'a [u64]>,
}

impl Core {
    /// A submitted plan is proposed; words alone only mark the comments they
    /// answered.
    pub(in crate::lean) fn handle_plan_answer(
        self: &Arc<Self>,
        answer: PlanAnswer<'_>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        match answer.plan {
            Ok(specs) => self.propose(
                answer.conversation,
                answer.project,
                answer.text,
                PlanProposal {
                    keep: answer.keep,
                    scope: answer.scope.as_deref(),
                    config: answer.config,
                    specs: &specs,
                },
                answer.addressed,
                cancel,
            ),
            Err(error) => self.record_invalid_plan(answer.conversation, &error),
        }
    }

    /// `submit_plan` refuses a malformed plan within the turn, so this is only
    /// reached when no plan was submitted or a stored one no longer passes.
    fn record_invalid_plan(&self, conversation: &str, error: &Error) -> Result<()> {
        self.store.append_event(
            conversation,
            None,
            None,
            "plan_invalid",
            &json!({"error":error.to_string(),"retrying":false,"retry":"Send a message to retry; your requirements are preserved."}),
        )?;
        Ok(())
    }

    pub(in crate::lean) fn emit_comment_reply(
        &self,
        conversation: &str,
        answered: u64,
        upto: u64,
    ) -> Result<()> {
        let replied: Vec<u64> = self
            .store
            .comments(conversation, "open")?
            .into_iter()
            .filter(|c| c.message > answered && c.message <= upto)
            .map(|c| c.id)
            .collect();
        self.store.append_event(
            conversation,
            None,
            None,
            "comment_replied",
            &json!({"comments": replied}),
        )?;
        Ok(())
    }
}
