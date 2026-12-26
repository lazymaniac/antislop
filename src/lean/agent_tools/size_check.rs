use super::*;
use crate::lean::code_size::{self, Exception, Report};
use std::path::Path;

impl Core {
    /// Sends a finished change back to its author in the same turn while the
    /// author can still fix its size or explain it.
    pub(super) fn check_change_size(
        &self,
        role: &str,
        args: &Value,
        result: &mut TurnResult,
    ) -> Result<()> {
        let TurnResult::Completed { report: text, .. } = result else {
            return Ok(());
        };
        let Some((id, false)) = task_role(role) else {
            return Ok(());
        };
        let task = self.store.task_by_id(id)?;
        let task = task.ok_or_else(|| Error::Invalid("task no longer exists".into()))?;
        let exceptions = Exception::list(&args["size_exceptions"])?;
        // The reviewer reads the reason of a failed measurement; it must not
        // keep the author from finishing.
        let Some(Ok(report)) = self.measure_worktree(&task) else {
            return Ok(());
        };
        if let Some(refusal) = code_size::refusal(&report, &exceptions) {
            return Err(Error::Invalid(refusal));
        }
        *text = code_size::with_exceptions(text, &report, &exceptions);
        Ok(())
    }

    fn measure_worktree(&self, task: &Task) -> Option<Result<Report>> {
        if merges_other_work(task) {
            return None;
        }
        let path = self.task_worktree_path(task).ok().flatten()?;
        let base = task.base.as_deref().filter(|_| path.exists())?;
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).ok()?;
        let purpose = git::CommitPurpose::WorkspaceSnapshot;
        let measure = || {
            let current = git::snapshot(&path, purpose)?;
            code_size::measure(&path, base, &current, &self.config_snapshot().code_size)
        };
        self.measures_size(&spec).then(measure)
    }

    fn measures_size(&self, spec: &TaskContract) -> bool {
        self.config_snapshot().code_size.enabled
            && spec.changes_code()
            && spec.kind != crate::config::WorkKind::Options
            && !spec.integration_batch
    }

    /// Adds the measured size of `task`'s recorded change to `changes`.
    pub(in crate::lean) fn with_change_size(
        &self,
        dir: &Path,
        task: &Task,
        spec: &TaskContract,
        changes: String,
    ) -> String {
        let (Some(base), Some(result)) = (&task.base, &task.result) else {
            return changes;
        };
        if !self.measures_size(spec) {
            return changes;
        }
        let limits = &self.config_snapshot().code_size;
        let note = match code_size::measure(dir, base, result, limits) {
            Ok(report) => code_size::note(&report),
            Err(error) => format!("{}: {error}", prompts::SIZE_FAILED),
        };
        format!("{changes}\n{note}")
    }
}

/// Whether the checkout may hold changes of others that `task.base` lacks.
fn merges_other_work(task: &Task) -> bool {
    let feedback = task.feedback.as_ref();
    feedback.is_some_and(|fields| {
        !fields["integration_repairs"].is_null() || !fields["checkpoint_merge"].is_null()
    })
}
