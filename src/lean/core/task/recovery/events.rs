use super::*;

pub(super) fn action_payload(work: &RecoveryWork, action: &str) -> serde_json::Value {
    json!({ "actor":work.actor, "task":work.task.id, "action":action, "status":work.task.status })
}

pub(super) fn append(core: &Core, work: &RecoveryWork, payload: &serde_json::Value) -> Result<()> {
    core.store.append_event(
        &work.req.conversation,
        None,
        Some(&work.req.plan),
        "task_recovery",
        payload,
    )?;
    Ok(())
}
