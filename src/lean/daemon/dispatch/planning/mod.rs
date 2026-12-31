use super::*;
use crate::lean::tasks::AgentSet;

/// A missing or unreadable current revision is stale as well.
pub(super) fn check_revision(
    expected: Option<&str>,
    current: impl FnOnce() -> Result<String>,
) -> Result<()> {
    if let Some(expected) = expected {
        require(
            current().is_ok_and(|token| token == expected),
            "stale_revision",
        )?;
    }
    Ok(())
}

pub(super) fn check_plan(
    core: &Core,
    conversation: &str,
    plan: &str,
    revision: Option<&str>,
) -> Result<()> {
    check_revision(revision, || core.plan_revision_token(conversation, plan))?;
    validate_conversation_plan(core, conversation, plan)
}

pub(super) fn choose_agents(
    core: &Arc<Core>,
    conversation: &str,
    agents: &AgentSet,
) -> Result<Value> {
    core.choose_agents(conversation, agents)?;
    Ok(json!({"agents": agents}))
}
