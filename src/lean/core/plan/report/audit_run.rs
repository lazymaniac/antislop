use super::{AuditOutcome, PlanAuditInput};
use crate::lean::core::plan::review::ReviewRecovery;
use crate::lean::core::task::verification::Report;
use crate::lean::prompts;
use crate::lean::*;

struct AuditScope {
    integrated: PathBuf,
    sources: String,
    /// What is known already: an earlier audit, and what the project's
    /// commands say about the joined result.
    notes: String,
}

impl Core {
    pub(super) fn run_report_audit(
        self: &Arc<Self>,
        input: &PlanAuditInput<'_>,
        (binding, verified): (&str, Option<Report>),
        recovery: Option<ReviewRecovery>,
    ) -> Result<AuditOutcome> {
        let assignment = self.audit_assignment(input, binding)?;
        let scope = self.audit_scope(input, verified)?;
        let project_text = scope.integrated.to_string_lossy().into_owned();
        self.review_with_assignment(
            input.conversation,
            AUDITOR,
            Some(input.plan_id),
            &scope.integrated,
            input.cancel,
            Some(assignment),
            recovery,
            |_first, request, inputs| {
                let audit_request = audit_request(&scope.sources, request);
                Ok(tasks::render_result_audit(
                    &project_text,
                    &audit_request,
                    input.results,
                    &scope.notes,
                    inputs,
                ))
            },
        )
    }

    /// Only a requested audit reads its payload back: to resume it and to
    /// mark the requests it answers as delivered.
    fn audit_assignment(
        &self,
        input: &PlanAuditInput<'_>,
        binding: &str,
    ) -> Result<store::WorkflowAssignment> {
        let (owner_kind, payload) = if input.automatic {
            ("audit", None)
        } else {
            let requests = self.pending_review_requests(input.conversation, AUDITOR)?;
            let payload = json!({"requests": requests});
            ("queued_audit", Some(payload.to_string()))
        };
        Ok(store::WorkflowAssignment {
            owner_kind: owner_kind.into(),
            owner_id: input.plan_id.to_owned(),
            payload,
            request_key: None,
            binding: Some(binding.to_owned()),
        })
    }

    fn audit_scope(
        &self,
        input: &PlanAuditInput<'_>,
        verified: Option<Report>,
    ) -> Result<AuditScope> {
        let (conversation, plan_id) = (input.conversation, input.plan_id);
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let integrated = if git::is_repository(&project) {
            self.session_worktree(conversation, &project)?
        } else {
            project.clone()
        };
        let mut sources = format!(
            prompts::template!(INTEGRATED_AUDIT_SCOPE),
            scope = self.plan_scope_context(conversation, plan_id)?,
            integrated = integrated.display()
        );
        // The untracked-artifacts sentence applies only to delivery audits
        // integrated elsewhere with a plan task delivering untracked outputs.
        if integrated != project && self.delivers_untracked(plan_id)? {
            sources.push_str(&format!(
                prompts::template!(INTEGRATED_AUDIT_UNTRACKED),
                project = project.display()
            ));
        }
        let verified = verified.map(|report| report.for_reviewer() + "\n\n");
        Ok(AuditScope {
            notes: self.previous_audit_note(conversation, plan_id)? + &verified.unwrap_or_default(),
            integrated,
            sources,
        })
    }

    fn delivers_untracked(&self, plan_id: &str) -> Result<bool> {
        Ok(self.store.plan_specs(plan_id)?.iter().any(|spec| {
            matches!(
                serde_json::from_value::<tasks::DeliveryMode>(spec["delivery"].clone()),
                Ok(tasks::DeliveryMode::Untracked)
            )
        }))
    }

    /// A re-audit of the same plan gets the one-line prior-audit handle;
    /// every auditor turn is an independent session with the full prompt.
    fn previous_audit_note(&self, conversation: &str, plan_id: &str) -> Result<String> {
        Ok(self
            .store
            .latest_audit_event(conversation)?
            .filter(|event| event.plan_id.as_deref() == Some(plan_id))
            .map(|event| {
                format!(
                    prompts::template!(AUDIT_PREVIOUS_AUDIT),
                    prior_ref = event.seq
                )
            })
            .unwrap_or_default())
    }
}

fn audit_request(sources: &str, request: &str) -> String {
    if request.is_empty() {
        sources.to_owned()
    } else {
        format!(
            prompts::template!(AUDIT_NEW_MESSAGES),
            sources = sources,
            request = request
        )
    }
}
