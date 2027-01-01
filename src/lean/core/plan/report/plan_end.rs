//! The commands of the project that run once, on what all tasks of a plan
//! built together. A failure is recorded like an audit that rejects the
//! result, so that the orchestrator has it repaired.

use super::{AuditOutcome, CANCELLED_AUDIT, PlanAuditInput};
use crate::config::CommandTime;
use crate::lean::core::plan::review::{ReviewOutcome, ReviewRecovery};
use crate::lean::core::task::verification::{Check, Report, Step, Subject};
use crate::lean::*;

impl Core {
    /// Whether anything of its own runs once the tasks of a plan are done,
    /// which a restart has to go on with.
    pub(in crate::lean) fn has_work_at_plan_end(&self, conversation: &str) -> Result<bool> {
        let config = self.config_snapshot();
        Ok(!config.commands_at(CommandTime::PlanEnd).is_empty()
            || self.audits_delivery(conversation)?)
    }

    /// The auditor's verdict, unless the commands reject the result first.
    pub(super) fn audit_after_commands(
        self: &Arc<Self>,
        input: &PlanAuditInput<'_>,
        binding: &str,
        recovery: Option<ReviewRecovery>,
    ) -> Result<AuditOutcome> {
        let verified = self.verify_plan(input)?;
        if let Some(rejected) = verified.as_ref().and_then(rejection) {
            return Ok(Ok(rejected));
        }
        // Cancelled while a command ran, so no auditor starts.
        if input.cancel.load(Ordering::SeqCst) {
            return Ok(Err(CANCELLED_AUDIT.into()));
        }
        self.run_report_audit(input, (binding, verified), recovery)
    }

    /// What the commands say about the joined result. `None` when there are
    /// none for it, or when they were cancelled.
    fn verify_plan(&self, input: &PlanAuditInput<'_>) -> Result<Option<Report>> {
        let config = self.config_snapshot();
        let commands = config.commands_at(CommandTime::PlanEnd);
        let project = PathBuf::from(self.store.conversation(input.conversation)?.project);
        if commands.is_empty() || !git::is_repository(&project) {
            return Ok(None);
        }
        let Some(base) = base_of(&project, input.tasks)? else {
            return Ok(None);
        };
        self.hold_checks_while_paused(input.conversation, input.cancel)?;
        let joined = self.session_worktree(input.conversation, &project)?;
        let result = git::snapshot(&joined, git::CommitPurpose::FinalAuditSnapshot)?;
        let subject = Subject {
            project: &project,
            worktree: None,
            base: &base,
            result: &result,
        };
        self.verify_result(&commands, subject, input.cancel, &|step| {
            if let Some(text) = told(step) {
                self.notice(input.conversation, &text);
            }
        })
    }

    /// Ends a plan that no auditor looks at. Only the commands can reject it.
    pub(super) fn end_without_auditor(
        &self,
        input: &PlanAuditInput<'_>,
        text: &mut String,
    ) -> Result<Option<u64>> {
        let verified = self.verify_plan(input)?;
        // The next start goes on with what a stop of the daemon interrupted.
        if self.fenced() {
            return Ok(None);
        }
        let rejected = verified.as_ref().and_then(rejection);
        if let Some(report) = verified {
            text.push_str(&format!(
                prompts::template!(PLAN_END_RESULTS),
                results = report.results()
            ));
        }
        if let Some(outcome) = rejected {
            let binding = self.final_audit_binding(input.conversation, input.plan_id)?;
            let audit = self.record_plan_audit(input, &binding, None, Ok(outcome), text)?;
            return Ok(Some(audit));
        }
        self.store
            .settle_final_audit_interruptions(input.conversation, input.plan_id, None)?;
        Ok(None)
    }
}

/// The commit that the code tasks of the plan began from; `None` when nothing
/// has to be checked, or not all of it is there yet.
fn base_of(project: &Path, tasks: &[Task]) -> Result<Option<String>> {
    if tasks.iter().any(|task| task.status != status::APPROVED) {
        return Ok(None);
    }
    let changed = tasks.iter().filter(|task| task.result.is_some());
    let mut bases = changed.filter_map(|task| task.base.clone());
    let Some(first) = bases.next() else {
        return Ok(None);
    };
    let common = bases.try_fold(first, |one, other| git::common_base(project, &one, &other));
    common.map(Some)
}

/// What the user reads about a step, because no agent works meanwhile.
fn told(step: Step<'_>) -> Option<String> {
    let Step::Running {
        command,
        position,
        total,
        at_base,
        log,
    } = step
    else {
        return None;
    };
    let log = log.display();
    Some(if at_base {
        format!(
            "`{command}` failed; now it runs on the code before the plan, to see whether it failed there too. Its output: {log}"
        )
    } else {
        format!(
            "All tasks are done. Now the command {position}/{total} of the project runs on what they built together: `{command}`. Its output: {log}"
        )
    })
}

/// The verdict on a result that a command fails on because of the plan.
fn rejection(report: &Report) -> Option<ReviewOutcome> {
    let findings: Vec<_> = report.failures().map(finding).collect();
    if findings.is_empty() {
        return None;
    }
    let failures: Vec<_> = report.failures().map(Check::failure).collect();
    Some(ReviewOutcome {
        report: format!(
            prompts::template!(PLAN_END_FAILURES),
            failures = failures.join("\n")
        ),
        verdict: Verdict {
            approved: false,
            findings,
            coverage: Default::default(),
            resolved: Vec::new(),
            resolution_evidence: Default::default(),
        },
    })
}

fn finding(check: &Check) -> serde_json::Value {
    let issue = format!(
        prompts::template!(PLAN_END_FINDING),
        command = check.command,
        status = check.status(),
        log = check.log.display()
    );
    json!({"severity": "high", "issue": issue, "where": "project"})
}

#[cfg(test)]
mod tests;
