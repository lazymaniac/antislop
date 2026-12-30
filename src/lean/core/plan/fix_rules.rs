//! What a plan must hold while its session fixes review findings.

use crate::lean::code_review::{fix_plan_refusal, fix_planning_rules};
use crate::lean::tasks::TaskContract;
use crate::lean::*;

impl Core {
    /// Refuses `specs` that do not fit the fix the session works on. A plan that
    /// proposes a changed scope is judged as if the user had accepted it, or
    /// it could never be put to them.
    pub(super) fn check_fix_plan(
        &self,
        conversation: &str,
        specs: &[TaskContract],
        proposes_scope_change: bool,
    ) -> Result<()> {
        let findings = self.store.fixed_finding_numbers(conversation)?;
        if findings.is_empty() {
            return Ok(());
        }
        let bound = !proposes_scope_change && self.code_tasks_bound(conversation)?;
        match fix_plan_refusal(specs, &findings, bound) {
            Some(problem) => Err(Error::Invalid(problem)),
            None => Ok(()),
        }
    }

    /// The rules the planner of a fix is told; empty for any other work.
    pub(in crate::lean) fn fix_planner_rules(&self, conversation: &str) -> Result<String> {
        let findings = self.store.fixed_finding_numbers(conversation)?;
        if findings.is_empty() {
            return Ok(String::new());
        }
        let bound = self.code_tasks_bound(conversation)?;
        Ok(fix_planning_rules(&findings, bound))
    }

    /// Whether each code task of a fix still has to name a finding.
    fn code_tasks_bound(&self, conversation: &str) -> Result<bool> {
        Ok(!self.store.fix_scope_changed(conversation)?)
    }
}

#[cfg(test)]
mod tests;
