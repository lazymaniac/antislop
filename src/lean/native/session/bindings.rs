//! What the gateway of a session is told about the turn it serves.
use super::*;
use crate::lean::code_review::CHECK_ROLE;
use crate::lean::git;
use crate::lean::mcp::Gateway;

/// Binds the part of the review that a check or confirm agent works on. Each
/// of their turns starts a session of its own, so binding it once is enough.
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

/// Refresh the gateway's reviewer selection from the exact turn
/// binding for `turn`. Non-reviewer turns clear it; reviewer turns
/// use the pinned (or legacy-derived) selection, erroring on a
/// missing/corrupt pin instead of rebuilding from live defaults.
pub(super) fn update_review_selection(core: &Core, turn: &str, gateway: &Gateway) -> Result<()> {
    let role = core
        .store
        .db()
        .query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
            row.get::<_, String>(0)
        })
        .optional()?;
    let Some(role) = role else {
        return gateway.clear_review_selection();
    };
    let Some((_, reviewer)) = crate::lean::task_role(&role) else {
        return gateway.clear_review_selection();
    };
    if !reviewer {
        return gateway.clear_review_selection();
    }
    match core.store.review_risk_binding_for_turn(turn)? {
        crate::lean::store::ReviewRiskBinding::Pinned(risks)
        | crate::lean::store::ReviewRiskBinding::Legacy(risks) => {
            gateway.set_review_selection(risks.into_iter().map(Into::into).collect())
        }
        crate::lean::store::ReviewRiskBinding::Unreviewed => Err(invalid(format!(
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
    gateway.set_reframing_mode(core.reframing_eligible(conversation)?)?;
    gateway.set_screen_offer(core.offers_review_screen(conversation)?)?;
    gateway
        .set_planner_planning_reports(core.store.team(conversation)?.planning_consultations())?;
    gateway.set_session_actions(core.store.has_finished_goal(conversation)?)
}
