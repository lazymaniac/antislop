use super::*;
use crate::lean::tasks::Team;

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

pub(super) fn select_team(
    core: &Arc<Core>,
    conversation: &str,
    team: &str,
    reason: String,
) -> Result<Value> {
    let parsed = Team::parse(team)?;
    let reason = if reason.trim().is_empty() {
        format!("User selected `{}` rigor mode in UI", parsed.name())
    } else {
        reason
    };
    if core.select_rigor(conversation, parsed, &reason)? {
        core.wake(conversation);
    }
    Ok(json!({"team": parsed.name(), "reason": reason}))
}
