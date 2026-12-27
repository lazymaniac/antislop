use super::*;

impl Core {
    pub(in crate::lean) fn resume_interrupted_revision(
        self: &Arc<Self>,
        claim: &InterruptionClaim,
    ) -> Result<()> {
        let Some((request_key, revision)) = self.revision_to_resume(claim)? else {
            return Ok(());
        };
        let conversation = claim.conversation_id.as_str();
        let registration = self.reserve_revision(
            conversation,
            &request_key,
            &revision,
            Reservation::Interrupted,
        )?;
        if !registration.fresh {
            return Ok(());
        }
        let reply_to_planner = self.revision_announced(conversation, &registration.request)?;
        self.process_fresh_revision(
            conversation,
            revision,
            registration,
            reply_to_planner,
            Some(claim.clone()),
        )?;
        Ok(())
    }

    /// The revision `claim` names, unless it is settled or already continues.
    fn revision_to_resume(
        &self,
        claim: &InterruptionClaim,
    ) -> Result<Option<(String, PlanRevision)>> {
        let job = self.store.revision_job(&claim.owner_id)?;
        match job["state"].as_str() {
            Some("interrupted") => {}
            Some("reviewing") => return Ok(None),
            _ => {
                self.store
                    .settle_workflow_interruption("revision_job", &claim.owner_id)?;
                return Ok(None);
            }
        }
        let retained = self.store.retained_revision(&claim.owner_id)?;
        let recovering = self.plan_review_recovering(&claim.conversation_id, &retained.1.plan)?;
        Ok((!recovering).then_some(retained))
    }

    /// Whether the orchestrator was told that the planner submitted `request`.
    fn revision_announced(&self, conversation: &str, request: &str) -> Result<bool> {
        let announced = format!(
            prompts::template!(REVISION_SUBMITTED_TO_ORCHESTRATOR),
            request
        );
        Ok(self
            .store
            .messages_by(conversation, ORCHESTRATOR_EVENT, 0)?
            .iter()
            .any(|message| message.text == announced))
    }
}
