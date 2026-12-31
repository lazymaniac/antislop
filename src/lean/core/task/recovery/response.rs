use super::*;

pub(super) fn interrupted(work: &RecoveryWork, notice: &str) -> TaskRecoveryResponse {
    TaskRecoveryResponse {
        task: work.task.id.clone(),
        status: work.task.status.clone(),
        round: work.task.round,
        integrated_files: Vec::new(),
        preserved_branch: None,
        new_freshness_token: work.req.freshness_token.clone(),
        notice: notice.into(),
    }
}

pub(super) fn build(core: &Core, work: &mut RecoveryWork) -> Result<TaskRecoveryResponse> {
    let token = core.task_freshness_token(&work.req.conversation, &work.req.plan, &work.task.id)?;
    Ok(TaskRecoveryResponse {
        task: work.task.id.clone(),
        status: work.task.status.clone(),
        round: work.task.round,
        integrated_files: std::mem::take(&mut work.integrated_files),
        preserved_branch: work.preserved_branch.take(),
        new_freshness_token: token,
        notice: std::mem::take(&mut work.notice),
    })
}
