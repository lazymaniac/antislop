//! What the gateway of a session is told about the turn it serves.
use super::*;
use crate::lean::code_review::CHECK_ROLE;
use crate::lean::git;
use crate::lean::mcp::Gateway;
use crate::lean::store::ReviewRiskBinding;
use crate::lean::task_role;

/// Binds the part of the review that a check or confirm agent works on. A new
/// CLI needs it, as it reads its tools once, and so does each turn: a CLI is
/// older than its turn when the user opened the terminal of the agent between
/// two of its lists of checks.
pub(super) fn bind_part_of_role(
    core: &Core,
    conversation: &str,
    role: &str,
    gateway: &Gateway,
) -> Result<()> {
    let Some((mut part, gate_commit)) = core.store.judged_part(conversation, role)? else {
        return Ok(());
    };
    // Only findings are checked against the files, so a confirm turn needs none.
    if let Some(commit) = gate_commit.filter(|_| role.starts_with(CHECK_ROLE)) {
        let repository = core.snapshot_repository(conversation, &commit)?;
        part.gate_files = Some(git::tree_line_counts(&repository, &commit)?);
    }
    gateway.set_review_part(part)
}

/// Binds what the agent of `turn` has to report on.
pub(super) fn bind_turn(
    core: &Core,
    conversation: &str,
    turn: &str,
    gateway: &Gateway,
) -> Result<()> {
    let role = core
        .store
        .db()
        .query_value::<String>("SELECT role FROM turns WHERE id=?1", [turn])
        .optional()?;
    let Some(role) = role else {
        return gateway.clear_review_selection();
    };
    bind_part_of_role(core, conversation, &role, gateway)?;
    update_review_selection(core, turn, &role, gateway)
}

/// Refresh the gateway's reviewer selection from the exact turn
/// binding for `turn`. Non-reviewer turns clear it; reviewer turns
/// use the pinned (or legacy-derived) selection, erroring on a
/// missing/corrupt pin instead of rebuilding from live defaults.
fn update_review_selection(core: &Core, turn: &str, role: &str, gateway: &Gateway) -> Result<()> {
    let Some((_, reviewer)) = task_role(role) else {
        return gateway.clear_review_selection();
    };
    if !reviewer {
        return gateway.clear_review_selection();
    }
    match core.store.review_risk_binding_for_turn(turn)? {
        ReviewRiskBinding::Pinned(risks) | ReviewRiskBinding::Legacy(risks) => {
            gateway.set_review_selection(risks.into_iter().map(Into::into).collect())
        }
        ReviewRiskBinding::Unreviewed => Err(invalid(format!(
            "reviewer turn {turn} has no pinned review risk binding; register it with the risk-retention turn API before launch"
        ))),
    }
}

pub(super) fn configure_tool_phase(
    core: &Core,
    conversation: &str,
    gateway: &Gateway,
) -> Result<()> {
    let interviewing = core
        .store
        .find_workflow(conversation)?
        .is_some_and(|workflow| workflow.interviewing());
    let planner_revision = core.revisions.view(conversation).is_some();
    let plan_running = core.activity.plan_running(conversation);
    gateway.set_tool_phase(interviewing, planner_revision, plan_running)?;
    gateway.set_own_agents(core.config_snapshot().agents.clone())?;
    gateway.set_reframing_mode(core.reframing_eligible(conversation)?)?;
    gateway.set_planner_planning_reports(core.agents(conversation)?.prepares_plan())?;
    gateway.set_session_actions(core.store.has_finished_goal(conversation)?)
}
