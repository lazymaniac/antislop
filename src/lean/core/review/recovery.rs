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
            let resumed = match claim.owner_kind.as_str() {
                "proposal" => {
                    self.wake(conversation);
                    Ok(())
                }
                "revision_job" => self.resume_interrupted_revision(&claim),
                "code_review" => self.resume_interrupted_code_review(&claim),
                "queued_audit" => self.resume_agent_reviews(conversation),
                "manual_review" => self.resume_interrupted_manual_review(&claim),
                _ => Ok(()),
            };
            if let Err(error) = resumed {
                self.notice(
                    conversation,
                    &format!("could not resume an interrupted review: {error}"),
                );
            }
        }
        Ok(())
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
            self.notice(
                &claim.conversation_id,
                &format!("Retired an interrupted review: {reason}"),
            );
        }
        Ok(())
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
