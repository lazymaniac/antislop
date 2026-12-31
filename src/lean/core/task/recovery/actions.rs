use super::*;

pub(super) fn keep_branch(core: &Core, work: &mut RecoveryWork) -> Result<()> {
    let branch = worktree_branch(&core.state, &work.task)?;
    let notice = format!("change preserved on branch {branch}; working tree untouched");
    work.task.status = status::NEEDS_USER.into();
    land(
        &mut work.task,
        Outcome::LeftOnBranch,
        "recovery",
        &notice,
        None,
        Some(&branch),
        &[],
    );
    note(&mut work.task, &notice);
    core.publish_task(&work.req.conversation, &work.task, None)?;
    let mut payload = events::action_payload(work, tasks::action::KEEP_ON_BRANCH);
    payload["detail"] = json!(tasks::bound(&notice, tasks::DETAIL_LIMIT));
    payload["branch"] = json!(branch);
    events::append(core, work, &payload)?;
    work.preserved_branch = Some(branch);
    work.notice = notice;
    Ok(())
}

pub(super) fn requeue(core: &Arc<Core>, work: &mut RecoveryWork) -> Result<()> {
    if !core.activity.plan_running(&work.req.conversation) {
        core.preflight_plan_start(&work.req.conversation, &work.req.plan)?;
    }
    let restart = work.req.action == RecoveryAction::RestartAgent;
    let (action, notice) = if restart {
        core.store.forget_task_sessions(&work.task.id)?;
        (
            tasks::action::RESTART_AGENT,
            "restarting the task's agent in a fresh session",
        )
    } else {
        (
            tasks::action::RETRY_WITH_GUIDANCE,
            "retrying task with guidance",
        )
    };
    queue_guidance(core, work)?;
    work.task.status = status::QUEUED.into();
    work.task.verdict = None;
    work.task.feedback = None;
    core.publish_task(&work.req.conversation, &work.task, None)?;
    core.store.settle_task_interruptions(&work.task.id)?;
    let mut payload = events::action_payload(work, action);
    if !restart {
        payload["message"] = json!(
            work.req
                .message
                .as_deref()
                .map(|m| tasks::bound(m, tasks::DETAIL_LIMIT))
        );
    }
    events::append(core, work, &payload)?;
    core.maybe_continue_plan(&work.req.conversation, &work.req.plan)?;
    work.notice = notice.into();
    Ok(())
}

pub(super) fn cancel(core: &Core, work: &mut RecoveryWork) -> Result<()> {
    work.task.status = status::CANCELLED.into();
    work.task.verdict = None;
    let notice = "task cancelled; its outstanding requirements remain unsatisfied".to_string();
    note(&mut work.task, &notice);
    core.publish_task(&work.req.conversation, &work.task, Some(&notice))?;
    core.store.settle_task_interruptions(&work.task.id)?;
    work.notice = notice;
    Ok(())
}

fn queue_guidance(core: &Core, work: &RecoveryWork) -> Result<()> {
    let Some(message) = &work.req.message else {
        return Ok(());
    };
    let role = format!("worker:{}", work.task.id);
    let mail = Mail {
        id: 0,
        created_ms: 0,
        delivered_turn: None,
        delivered_ms: None,
        sender: RUNTIME.into(),
        recipient: role.clone(),
        kind: "guidance".into(),
        text: message.clone(),
        state: "queued".into(),
    };
    core.store
        .add_mail(&work.req.conversation, &role, &mail)
        .map(|_| ())
}
