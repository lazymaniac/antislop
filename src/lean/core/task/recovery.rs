use crate::lean::core::task::feedback_helpers::{event_files, land, note};
use crate::lean::core::worktree::paths::worktree_branch;
use crate::lean::store::InterruptionClaim;
use crate::lean::*;

use crate::lean::core::state::OperationLease;
use std::sync::MutexGuard;

mod actions;
mod admission;
mod events;
mod held_mail;
mod integrate;
mod manual;
mod orchestrator_retry;
mod prepare;
mod response;
mod scope;
#[cfg(test)]
mod test_support;

const CHANGED_AFTER_REVIEW: &str =
    "manual recovery files changed after review; review the current working tree again";

pub(in crate::lean) struct RecoveryWork {
    pub(in crate::lean) req: TaskRecoveryRequest,
    pub(in crate::lean) actor: String,
    pub(in crate::lean) project: PathBuf,
    pub(in crate::lean) config: Arc<Config>,
    pub(in crate::lean) spec: TaskContract,
    pub(in crate::lean) task: Task,
    pub(in crate::lean) token: String,
    pub(in crate::lean) integrated_files: Vec<String>,
    pub(in crate::lean) preserved_branch: Option<String>,
    pub(in crate::lean) notice: Option<String>,
    pub(in crate::lean) cancel: Arc<AtomicBool>,
    pub(in crate::lean) interrupted: Option<InterruptionClaim>,
}

impl Core {
    pub(in crate::lean) fn recover_task_as(
        self: &Arc<Self>,
        req: TaskRecoveryRequest,
        actor: &str,
    ) -> Result<TaskRecoveryResponse> {
        self.recover_task_continuing(req, actor, None)
    }

    pub(in crate::lean) fn resume_interrupted_manual_review(
        self: &Arc<Self>,
        claim: &InterruptionClaim,
    ) -> Result<()> {
        let Some(task) = self.store.task_by_id(&claim.owner_id)? else {
            return self.retire_review_claim(claim, "the manually reviewed task no longer exists");
        };
        let active = self
            .activity
            .operations
            .lock()
            .expect("operation leases")
            .values()
            .any(|operation| operation.task.as_deref() == Some(&task.id));
        if active {
            return Ok(());
        }
        let waiting = task.status == status::NEEDS_USER
            && task
                .feedback
                .as_ref()
                .is_some_and(|feedback| feedback["manual_review"]["round"] == task.round);
        if !waiting {
            return self.retire_review_claim(
                claim,
                "the task is no longer waiting for its manual snapshot review",
            );
        }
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
        let claim = claim.clone();
        let core = self.clone();
        std::thread::spawn(move || {
            let conversation = request.conversation.clone();
            if let Err(error) = core.recover_task_continuing(request, "user", Some(claim.clone()))
                && !core.fenced()
                && let Err(error) = core.retire_review_claim(
                    &claim,
                    &format!("could not resume the manual snapshot review: {error}"),
                )
            {
                core.notice(
                    &conversation,
                    &format!("could not retire the manual snapshot review: {error}"),
                );
            }
        });
        Ok(())
    }

    fn recover_task_continuing(
        self: &Arc<Self>,
        req: TaskRecoveryRequest,
        actor: &str,
        interrupted: Option<InterruptionClaim>,
    ) -> Result<TaskRecoveryResponse> {
        let operation = self.operation(&req.conversation)?;
        if let Some(response) = admission::signal(self, &req, actor)? {
            return Ok(response);
        }
        admission::require_free(self, &req)?;
        let source = self.locks.source(&req.conversation);
        let held_source = scope::hold(&source, &operation.cancel)?;
        require(
            !operation.cancel.load(Ordering::SeqCst),
            "recovery cancelled",
        )?;
        let mut work = load_bound(self, req, actor, &operation)?;
        work.interrupted = interrupted;
        if let Some(response) = admission::admit(self, &mut work)? {
            return Ok(response);
        }
        let reply = act(self, &mut work, &operation, held_source)
            .and_then(|()| response::build(self, &work));
        if !self.fenced() && self.activity.manual_review_running(&work.task.id) {
            let (plan, task) = (&work.req.plan, &work.task.id);
            held_mail::end_review(self, operation, &work.req.conversation, plan, task);
        }
        reply
    }
}

fn load_bound(
    core: &Core,
    req: TaskRecoveryRequest,
    actor: &str,
    operation: &OperationLease<'_>,
) -> Result<RecoveryWork> {
    let mut work = prepare::load(core, req, actor)?;
    work.cancel = operation.cancel.clone();
    operation.bind_task(&work.task.id);
    Ok(work)
}

/// Takes the primary tree where the action needs it, then runs the action. The
/// locks are held until it ends, except by a manual review.
fn act(
    core: &Arc<Core>,
    work: &mut RecoveryWork,
    operation: &OperationLease<'_>,
    source: MutexGuard<'_, ()>,
) -> Result<()> {
    let primary = scope::primary(core, work)?;
    let primary = primary
        .as_ref()
        .map(|lock| scope::hold(lock, &operation.cancel))
        .transpose()?;
    let applied = match work.req.action {
        RecoveryAction::ReviewManualSnapshot => {
            return manual::apply(core, work, operation, (source, primary));
        }
        RecoveryAction::IntegrateWithConsent => integrate::apply(core, work),
        RecoveryAction::KeepOnBranch => actions::keep_branch(core, work),
        RecoveryAction::RetryWithGuidance => actions::retry(core, work),
        RecoveryAction::RestartAgent => actions::restart(core, work),
        RecoveryAction::CancelTask => actions::cancel(core, work),
    };
    applied.or_else(|error| settle_failure(core, work, error))
}

/// Stops the task whose action was cancelled or could not start its agent, and
/// returns the action's error.
fn settle_failure(core: &Core, work: &RecoveryWork, error: Error) -> Result<()> {
    if core.fenced() {
        return Err(error);
    }
    if work.cancel.load(Ordering::SeqCst) {
        stop_cancelled(core, work, &error)?;
    } else if matches!(
        work.req.action,
        RecoveryAction::RestartAgent | RecoveryAction::RetryWithGuidance
    ) {
        record_failure(core, work, &error)?;
    }
    Err(error)
}

fn stop_cancelled(core: &Core, work: &RecoveryWork, error: &Error) -> Result<()> {
    if let Some(mut current) = core.store.task_by_id(&work.task.id)?
        && current.status != status::CANCELLED
    {
        core.stop(
            &work.req.conversation,
            &mut current,
            status::CANCELLED,
            Some(&error.to_string()),
        )?;
    }
    Ok(())
}

fn record_failure(core: &Core, work: &RecoveryWork, error: &Error) -> Result<()> {
    let reason = error.to_string();
    // Reload: an error may have happened after a partial state change.
    let mut task = core.task(&work.req.plan, &work.task.id)?;
    core.stop(
        &work.req.conversation,
        &mut task,
        status::FAILED,
        Some(&reason),
    )?;
    core.store.append_event(
        &work.req.conversation,
        None,
        Some(&work.req.plan),
        "task_recovery_failed",
        &json!({"task": task.id, "action": work.req.action, "actor": work.actor, "reason": reason}),
    )?;
    Ok(())
}

/// Whether the working tree still has the content `revision` has in `files`.
fn keeps_content(project: &Path, revision: &str, files: &[String]) -> Result<bool> {
    let current = git::snapshot(project, git::CommitPurpose::WorkspaceSnapshot)?;
    Ok(git::matching_paths(project, revision, &current, files)?.len() == files.len())
}

fn ensure_current(core: &Core, work: &RecoveryWork) -> Result<()> {
    core.store.assert_task_inputs(&work.task)?;
    require(
        !work.cancel.load(Ordering::SeqCst)
            && core.store.task_by_id(&work.task.id)?.is_some_and(|task| {
                !matches!(
                    task.status.as_str(),
                    status::CANCELLED | status::STALE | "superseded"
                )
            }),
        "recovery cancelled or superseded",
    )
}

#[cfg(test)]
mod artifact_recovery_tests {
    use super::*;

    #[test]
    fn consented_artifact_recovery_prepares_without_recursively_locking_integration() {
        let (directory, core, conversation, mut task, _turn) = test_support::recovery_fixture();
        let project = directory.path();
        git::ok(project, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(project.join("source.txt"), "base").unwrap();
        let base = git::commit_all(project, git::CommitPurpose::TestFixture).unwrap();
        let writer_root = tempfile::tempdir().unwrap();
        let writer = writer_root.path().join("writer");
        git::add_worktree(project, &writer, "artifact-recovery-writer", &base).unwrap();
        std::fs::write(writer.join("result.md"), "reviewed artifact").unwrap();
        let change = git::commit_artifacts(
            &writer,
            &["result.md".into()],
            git::CommitPurpose::TestFixture,
            true,
        )
        .unwrap();
        task.spec["change_kind"] = json!("artifact");
        task.spec["delivery"] = json!("untracked");
        task.spec["outputs"] = json!(["result.md"]);
        task.base = Some(base);
        task.result = Some(change);
        task.status = status::NEEDS_USER.into();
        task.verdict = Some(json!({"approved":true,"findings":[]}));
        core.store
            .db()
            .execute(
                "UPDATE tasks SET spec=?2 WHERE id=?1",
                rusqlite::params![task.id, task.spec.to_string()],
            )
            .unwrap();
        core.store.update_task(&task).unwrap();
        let token = core
            .task_freshness_token(&conversation, &task.plan_id, &task.id)
            .unwrap();
        let req = TaskRecoveryRequest {
            conversation: conversation.clone(),
            plan: task.plan_id.clone(),
            task: task.id.clone(),
            action: RecoveryAction::IntegrateWithConsent,
            consent_files: Some(vec!["result.md".into()]),
            freshness_token: token,
            message: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = core.clone();
        std::thread::spawn(move || {
            let _ = tx.send(worker.recover_task(req));
        });
        let response = rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .expect("artifact recovery blocked on a shared scope lock")
            .unwrap();
        assert_eq!(response.status, status::APPROVED);
        assert_eq!(
            std::fs::read_to_string(project.join("result.md")).unwrap(),
            "reviewed artifact"
        );
    }
}
