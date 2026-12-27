use super::*;

impl Core {
    pub(super) fn recovery_running(&self, task: &str) -> bool {
        self.activity
            .operations
            .lock()
            .expect("operation leases")
            .values()
            .any(|operation| operation.task.as_deref() == Some(task))
    }

    pub(super) fn continue_manual_review(
        self: &Arc<Self>,
        claim: &InterruptionClaim,
        task: &Task,
    ) -> Result<()> {
        let request = TaskRecoveryRequest {
            conversation: claim.conversation_id.clone(),
            plan: task.plan_id.clone(),
            task: task.spec["id"].as_str().unwrap_or_default().to_owned(),
            action: RecoveryAction::ReviewManualSnapshot,
            consent_files: None,
            freshness_token: self.task_freshness_token(
                &claim.conversation_id,
                &task.plan_id,
                &task.id,
            )?,
            message: None,
        };
        let core = self.clone();
        let claim = claim.clone();
        std::thread::spawn(move || core.run_continued_manual_review(request, &claim));
        Ok(())
    }

    fn run_continued_manual_review(
        self: &Arc<Self>,
        request: TaskRecoveryRequest,
        claim: &InterruptionClaim,
    ) {
        if let Err(error) = self.recover_task_continuing(request, "user", Some(claim.clone()))
            && !self.fenced()
            && let Err(error) = self.retire_review_claim(
                claim,
                &format!("could not resume the manual snapshot review: {error}"),
            )
        {
            let review = self.interrupted_review_name(claim);
            self.notice(
                &claim.conversation_id,
                &format!("could not retire the {review}: {error}"),
            );
        }
    }
}
