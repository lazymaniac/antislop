use crate::lean::core::plan::review::{ReviewOutcome, ReviewRecovery};
use crate::lean::store::InterruptionClaim;
use crate::lean::turn_result::TurnResult;
use crate::lean::*;
use serde_json::Value;
use std::collections::BTreeMap;

pub(in crate::lean) enum ReviewContinuation {
    Decided {
        origin: String,
        outcome: ReviewOutcome,
    },
    Run(Option<ReviewRecovery>),
}

/// Whether `resume_interrupted_reviews` continues what `claim` stands for.
pub(in crate::lean::core) fn is_resumed_review(claim: &InterruptionClaim) -> bool {
    matches!(
        claim.owner_kind.as_str(),
        "proposal"
            | "revision_job"
            | "code_review"
            | "queued_review"
            | "queued_audit"
            | "manual_review"
    )
}

impl Core {
    pub(in crate::lean) fn resume_interrupted_reviews(
        self: &Arc<Self>,
        conversation: &str,
    ) -> Result<()> {
        if self.fenced() || self.store.paused(conversation)? {
            return Ok(());
        }
        let newest: BTreeMap<_, _> = self
            .store
            .pending_interruption_claims(conversation)?
            .into_iter()
            .map(|claim| ((claim.owner_kind.clone(), claim.owner_id.clone()), claim))
            .collect();
        for claim in newest.into_values() {
            if let Err(error) = self.resume_interrupted_review(&claim) {
                self.notice(
                    conversation,
                    &format!(
                        "could not resume an interrupted review ({}): {error}",
                        self.interrupted_review_name(&claim)
                    ),
                );
            }
        }
        Ok(())
    }

    fn resume_interrupted_review(self: &Arc<Self>, claim: &InterruptionClaim) -> Result<()> {
        let conversation = claim.conversation_id.as_str();
        match claim.owner_kind.as_str() {
            "proposal" => {
                self.wake(conversation);
                Ok(())
            }
            "revision_job" => self.resume_interrupted_revision(claim),
            "code_review" => self.resume_interrupted_code_review(claim),
            "queued_review" => self.resume_queued_request(claim, PLAN_REVIEWER),
            "queued_audit" => self.resume_queued_request(claim, AUDITOR),
            "manual_review" => self.resume_interrupted_manual_review(claim),
            _ => Ok(()),
        }
    }

    /// Another turn of `role` can take a held request, such as an automatic
    /// review; then only a recorded verdict is left to publish.
    fn resume_queued_request(
        self: &Arc<Self>,
        claim: &InterruptionClaim,
        role: &str,
    ) -> Result<()> {
        let conversation = claim.conversation_id.as_str();
        if self.store.pending_mail(conversation, role)?.is_empty()
            && matches!(
                self.unchanged_review_continuation(claim)?,
                ReviewContinuation::Run(_)
            )
        {
            return self.retire_review_claim(claim, "another turn took its request");
        }
        self.resume_agent_reviews(conversation)
    }

    pub(in crate::lean) fn retire_review_claim(
        &self,
        claim: &InterruptionClaim,
        reason: &str,
    ) -> Result<()> {
        if self
            .store
            .settle_workflow_interruption(&claim.owner_kind, &claim.owner_id)?
        {
            let review = self.interrupted_review_name(claim);
            self.notice(
                &claim.conversation_id,
                &format!("Retired an interrupted review ({review}): {reason}"),
            );
        }
        Ok(())
    }

    pub(in crate::lean) fn interrupted_review_name(&self, claim: &InterruptionClaim) -> String {
        let review = match claim.owner_kind.as_str() {
            "proposal" => "plan review",
            "revision_job" => "plan revision review",
            "code_review" => "code review",
            "queued_review" => "requested plan review",
            "queued_audit" => "requested audit",
            "manual_review" => "manual snapshot review",
            other => other,
        };
        let owner = self.store.task_by_id(&claim.owner_id).ok().flatten();
        let task = owner.as_ref().and_then(|task| task.spec["id"].as_str());
        match (task, &claim.plan_id) {
            (Some(task), _) => format!("{review} of task {task}"),
            (None, Some(plan)) => format!("{review} of plan {plan}"),
            (None, None) => review.to_owned(),
        }
    }

    pub(in crate::lean) fn pending_review_requests(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<Vec<Value>> {
        Ok(self
            .store
            .pending_mail(conversation, role)?
            .into_iter()
            .map(|mail| json!({"id": mail.id, "text": mail.text}))
            .collect())
    }

    pub(in crate::lean) fn has_uncovered_requests(
        &self,
        claim: &InterruptionClaim,
        role: &str,
    ) -> Result<bool> {
        let claimed: Value = match &claim.payload {
            Some(payload) => serde_json::from_str(payload)?,
            None => Value::Null,
        };
        let covered: Vec<_> = claimed["requests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|request| request["id"].as_u64())
            .collect();
        Ok(self
            .store
            .pending_mail(&claim.conversation_id, role)?
            .iter()
            .any(|mail| !covered.contains(&mail.id)))
    }

    pub(in crate::lean) fn pending_review_claim(
        &self,
        conversation: &str,
        kind: &str,
    ) -> Result<Option<InterruptionClaim>> {
        Ok(self
            .store
            .pending_interruption_claims(conversation)?
            .into_iter()
            .filter(|claim| claim.owner_kind == kind)
            .max_by_key(|claim| claim.created_ms))
    }

    pub(in crate::lean) fn review_continuation(
        &self,
        claim: &InterruptionClaim,
        role: &str,
        changed: Option<&str>,
    ) -> Result<ReviewContinuation> {
        if let Some(reason) = changed {
            self.notice(
                &claim.conversation_id,
                &format!("Not continuing the interrupted {role} review; reviewing the current scope instead: {reason} since the interrupted review started"),
            );
            return Ok(ReviewContinuation::Run(None));
        }
        self.unchanged_review_continuation(claim)
    }

    pub(in crate::lean) fn unchanged_review_continuation(
        &self,
        claim: &InterruptionClaim,
    ) -> Result<ReviewContinuation> {
        let Some(recovery) = ReviewRecovery::of(claim) else {
            return Ok(ReviewContinuation::Run(None));
        };
        Ok(match self.store.turn_result(&recovery.origin)? {
            Some(TurnResult::Review { report, verdict }) => ReviewContinuation::Decided {
                origin: recovery.origin,
                outcome: ReviewOutcome { report, verdict },
            },
            _ => ReviewContinuation::Run(Some(recovery)),
        })
    }
}
