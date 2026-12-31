use super::*;

pub(super) fn load(core: &Core, req: TaskRecoveryRequest, actor: &str) -> Result<RecoveryWork> {
    if actor == "orchestrator" {
        require(
            core.store.accepted_plan(&req.conversation)?.as_deref() == Some(&req.plan),
            "retry_task plan was replaced; use a fresh orchestration turn",
        )?;
        require(
            !matches!(
                core.store.open_user_decision(&req.conversation)?,
                Some(Some(_))
            ),
            "an unanswered user decision is open; task recovery cannot bypass it",
        )?;
    }
    let config = core.config_snapshot();
    let conv = core.store.conversation(&req.conversation)?;
    let project = PathBuf::from(conv.project);
    let task = core.task(&req.plan, &req.task)?;
    let spec = serde_json::from_value(task.spec.clone())?;
    core.store.assert_task_inputs(&task)?;
    let token = core.task_freshness_token(&req.conversation, &req.plan, &task.id)?;
    validate_request(&req, &task, &token)?;
    Ok(RecoveryWork {
        req,
        actor: actor.into(),
        project,
        config,
        spec,
        task,
        integrated_files: Vec::new(),
        preserved_branch: None,
        notice: String::new(),
        cancel: Arc::new(AtomicBool::new(false)),
        interrupted: None,
    })
}

fn validate_request(req: &TaskRecoveryRequest, task: &Task, token: &str) -> Result<()> {
    require(req.freshness_token == token, "stale_token")?;
    require(
        allowed_status(&req.action, &task.status),
        "task is not waiting for recovery",
    )
}

fn allowed_status(action: &RecoveryAction, status: &str) -> bool {
    can_interrupt(action) && matches!(status, status::QUEUED | status::WORKING | status::REVIEWING)
        || matches!(
            status,
            status::COORDINATING
                | status::NEEDS_USER
                | status::WAITING
                | status::FAILED
                | status::SKIPPED
                | status::CANCELLED
        )
}

pub(super) fn can_interrupt(action: &RecoveryAction) -> bool {
    matches!(
        action,
        RecoveryAction::RestartAgent | RecoveryAction::CancelTask
    )
}

pub(super) fn interrupt_if_active(
    core: &Core,
    work: &RecoveryWork,
) -> Option<TaskRecoveryResponse> {
    if !can_interrupt(&work.req.action) {
        return None;
    }
    let active = core
        .activity
        .task_cancels
        .lock()
        .expect("task cancel mutex");
    let (_, cancel) = active.get(&work.task.id)?;
    queue_restart(core, work);
    cancel.store(true, Ordering::SeqCst);
    Some(response::interrupted(
        work,
        "stopping the current round before restarting the agent",
    ))
}

fn queue_restart(core: &Core, work: &RecoveryWork) {
    core.activity
        .task_restarts
        .lock()
        .expect("task restart mutex")
        .insert(work.task.id.clone(), work.req.clone());
}
