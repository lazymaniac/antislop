//! What a recovery request passes before it may act on its task.
use super::*;

/// Stops what runs for the task of a cancel or restart, without waiting for
/// the source scope an integration or another recovery may hold.
pub(super) fn signal(
    core: &Arc<Core>,
    req: &TaskRecoveryRequest,
    actor: &str,
) -> Result<Option<TaskRecoveryResponse>> {
    if !matches!(
        req.action,
        RecoveryAction::CancelTask | RecoveryAction::RestartAgent
    ) {
        return Ok(None);
    }
    // Validate the caller's token before signalling.
    let mut preview = prepare::load(core, req.clone(), actor)?;
    let _graph = core.locks.graph();
    core.store.assert_task_inputs(&preview.task)?;
    if let Some(response) = prepare::interrupt_if_active(core, &mut preview) {
        core.cancel_task_operations(&req.conversation, &preview.task.id);
        return Ok(Some(response));
    }
    cancel_recovery(core, &mut preview)
}

/// Cancels a recovery operation that works on the task.
fn cancel_recovery(
    core: &Core,
    preview: &mut RecoveryWork,
) -> Result<Option<TaskRecoveryResponse>> {
    let conversation = preview.req.conversation.clone();
    let operations = core.activity.operations.lock().expect("operation leases");
    let matching = operations
        .values()
        .filter(|op| {
            op.conversation == conversation && op.task.as_deref() == Some(&preview.task.id)
        })
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return Ok(None);
    }
    require(
        preview.req.action == RecoveryAction::CancelTask,
        "manual recovery is active; cancel the task before restarting its agent",
    )?;
    for op in matching {
        op.cancel.store(true, Ordering::SeqCst);
    }
    stop_cancelling(core, preview).map(Some)
}

fn stop_cancelling(core: &Core, preview: &mut RecoveryWork) -> Result<TaskRecoveryResponse> {
    preview.task = core
        .store
        .task_by_id(&preview.task.id)?
        .ok_or_else(|| Error::Invalid("recovery task disappeared".into()))?;
    core.stop(
        &preview.req.conversation,
        &mut preview.task,
        status::CANCELLED,
        Some("manual recovery cancellation requested"),
    )?;
    let mut response = response::interrupted(preview);
    response.notice = "cancelling the active recovery operation".into();
    Ok(response)
}

/// A manual review holds no lock while its reviewer works, so only a cancel
/// may act on its task until it has ended.
pub(super) fn require_no_review(core: &Core, action: &RecoveryAction, task: &str) -> Result<()> {
    require(
        *action == RecoveryAction::CancelTask || !core.activity.manual_review_running(task),
        "manual recovery is active; cancel the task and wait for its review to end",
    )
}

/// The checks made before waiting for the conversation's source scope.
pub(super) fn require_free(core: &Core, req: &TaskRecoveryRequest) -> Result<()> {
    require_no_review(core, &req.action, &req.task)?;
    require(
        req.action == RecoveryAction::CancelTask
            || core
                .store
                .unsettled_parks(Some(&req.conversation), None, Some(&req.task))?
                .is_empty(),
        "this task's turn is parked on a provider limit; cancel the task first",
    )
}

/// The checks made again once the source scope is held.
pub(super) fn admit(core: &Core, work: &mut RecoveryWork) -> Result<Option<TaskRecoveryResponse>> {
    require_no_review(core, &work.req.action, &work.task.id)?;
    let _graph = core.locks.graph();
    let _integration = core.locks.integration();
    core.store.assert_task_inputs(&work.task)?;
    Ok(prepare::interrupt_if_active(core, work))
}
