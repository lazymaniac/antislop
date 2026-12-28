use super::*;
use serde_json::Value;
mod agents;
mod approvals;
mod conversation;
mod graph;
mod mail;
mod plan;
mod review_work;
mod reviews;
mod tasks;

pub(in crate::lean::tui) use conversation::session_action_message;

pub(super) fn apply(
    view: &mut View,
    event: &Value,
    action_origin: ActionMessageOrigin,
) -> Option<SessionActionSettlement> {
    view.event_created_ms = event["created_ms"].as_i64();
    view.layout_revision = view.layout_revision.wrapping_add(1);
    view.after = event["seq"].as_u64().unwrap_or(view.after);
    let payload = &event["payload"];
    let turn = event["turn_id"].as_str().unwrap_or_default();
    let key = view.roles.get(turn).cloned().unwrap_or_default();
    let kind = event["kind"].as_str().unwrap_or_default();
    if !event_is_visible(kind, payload, &key) {
        return None;
    }
    if kind == "session_action_result" {
        return conversation::on_session_action_result(view, payload, turn);
    }
    if kind == "message" && payload["internal"] != true {
        return conversation::on_transcript_message(view, event, payload, action_origin);
    }
    let handler = if kind == "message" {
        Some(conversation::on_message as Handler)
    } else {
        HANDLERS
            .iter()
            .find(|(name, _)| *name == kind)
            .map(|(_, handler)| *handler)
    };
    if let Some(handler) = handler {
        handler(view, event, payload, key, turn);
    }
    None
}

/// Arrival key of the event being projected: the sequence the daemon assigned.
/// An event without a sequence reuses the last sequence this view projected,
/// so it keeps the position of the event it arrived with rather than jumping.
pub(super) fn arrival_seq(view: &View, event: &Value) -> u64 {
    event["seq"].as_u64().unwrap_or(view.after)
}

fn event_is_visible(kind: &str, payload: &Value, key: &str) -> bool {
    (kind != "agent_final"
        || matches!(key, crate::lean::PLANNER | ORCHESTRATOR)
        || key.starts_with("worker:")
        || key.starts_with("reviewer:"))
        && kind != "agent_tool_rejected"
        && (kind != "mail" || payload["kind"] != "copy")
}

type Handler = fn(&mut View, &Value, &Value, String, &str);

const HANDLERS: &[(&str, Handler)] = &[
    (
        "user_decision_requested",
        conversation::on_user_decision_requested,
    ),
    (
        "scope_confirmation_requested",
        conversation::on_scope_confirmation_requested,
    ),
    ("interview_question", conversation::on_interview_question),
    ("interview_reframing", conversation::on_interview_reframing),
    ("session_started", conversation::on_session_started),
    ("session_completed", conversation::on_session_completed),
    ("session_finalizing", conversation::on_session_finalizing),
    ("session_cleanup_pending", reviews::on_notice),
    ("team_selected", conversation::on_team_selected),
    ("agent_final", agents::on_agent_final),
    ("planning_progress", conversation::on_planning_progress),
    ("workflow", conversation::on_workflow),
    ("turn_started", agents::on_turn_started),
    ("turn_queued", agents::on_turn_queued),
    ("turn_finished", agents::on_turn_finished),
    ("agent_switched", agents::on_agent_switched),
    ("turn_parked", agents::on_turn_parked),
    ("turn_waking", agents::on_turn_waking),
    ("provider_activity", agents::on_provider_activity),
    ("graph_task", graph_task),
    (
        "scope_revision_resolved",
        conversation::on_scope_revision_resolved,
    ),
    ("graph_updated", graph_updated),
    ("plan_proposed", plan::on_plan_proposed),
    ("plan_rejected", plan::on_plan_rejected),
    ("plan_review", plan::on_plan_review),
    ("plan_invalid", plan::on_plan_invalid),
    ("task", task),
    ("comment_replied", mail::on_comment_replied),
    ("comment_forwarded", mail::on_comment_forwarded),
    ("paused", reviews::on_paused),
    ("approval_requested", approvals::on_approval_requested),
    ("approval_resolved", approvals::on_approval_resolved),
    ("approval_escalated", approvals::on_approval_escalated),
    ("approval_mode_changed", approvals::on_approval_mode_changed),
    ("notice", reviews::on_notice),
    ("runtime_activation", reviews::on_notice),
    ("check", tasks::on_check),
    ("project_check", project_check),
    ("integration", integration),
    ("task_recovery", task_recovery),
    ("mail", mail_message),
    ("mail_delivered", mail::on_mail_delivered),
    ("mail_rejected", mail_rejected),
    ("audit", reviews::on_audit),
    ("code_review", reviews::on_code_review),
    ("code_review_requested", reviews::on_review_requested),
    ("code_review_progress", reviews::on_review_progress),
    ("code_review_work", review_work::on_review_work),
    ("code_review_summary", reviews::on_written_summary),
    ("review_offered", reviews::on_review_offered),
    ("review_offer_answered", reviews::on_offer_answered),
    ("comment", comment),
];

fn graph_task(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    graph::on_graph_task(view, payload);
}
fn graph_updated(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    graph::on_graph_updated(view, payload);
}
fn task(view: &mut View, event: &Value, payload: &Value, _: String, _: &str) {
    if event["plan_id"]
        .as_str()
        .is_some_and(|plan| Some(plan) != view.plan.as_deref())
    {
        return;
    }
    tasks::on_task(view, payload);
}
fn project_check(view: &mut View, event: &Value, payload: &Value, _: String, _: &str) {
    if event["plan_id"]
        .as_str()
        .is_none_or(|plan| Some(plan) == view.plan.as_deref())
    {
        tasks::on_project_check(view, event, payload);
    }
}
fn integration(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    tasks::on_integration(view, payload);
}
fn task_recovery(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    tasks::on_task_recovery(view, payload);
}
fn mail_message(view: &mut View, event: &Value, payload: &Value, _: String, _: &str) {
    mail::on_mail(view, event, payload);
}
fn mail_rejected(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    mail::on_mail_rejected(view, payload);
}
fn comment(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    mail::on_comment(view, payload);
}

#[cfg(test)]
mod check_tests;
