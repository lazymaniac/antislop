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
    let kind = event["kind"].as_str().unwrap_or_default();
    match kind {
        "session_action_result" => {
            return conversation::on_session_action_result(view, payload, turn);
        }
        "message" if payload["internal"] != true => {
            return conversation::on_transcript_message(view, event, payload, action_origin);
        }
        "user_decision_requested" => conversation::on_user_decision_requested(view, payload),
        "scope_confirmation_requested" => {
            conversation::on_scope_confirmation_requested(view, payload)
        }
        "interview_question" => conversation::on_interview_question(view, payload),
        "code_review_fix_started" => {
            conversation::close_question(view);
            conversation::forget_agents(view);
        }
        "interview_reframing" => conversation::on_interview_reframing(view, payload),
        "session_started" => conversation::on_session_started(view, payload),
        "session_completed" => conversation::on_session_completed(view, event, payload),
        "session_finalizing" => conversation::on_session_finalizing(view, payload),
        "session_cleanup_pending" | "notice" | "runtime_activation" => {
            reviews::on_notice(view, payload)
        }
        "agents_chosen" => conversation::on_agents_chosen(view, payload),
        "agent_final" => agents::on_agent_final(view, payload, turn),
        "planning_progress" => conversation::on_planning_progress(view, payload),
        "workflow" => conversation::on_workflow(view, event, payload),
        "turn_started" => agents::on_turn_started(view, event, payload, turn),
        "turn_queued" => agents::on_turn_queued(view, payload, turn),
        "turn_finished" => agents::on_turn_finished(view, event, payload, turn),
        "agent_switched" => agents::on_agent_switched(view, event, payload),
        "turn_parked" => agents::on_turn_parked(view, event, payload, turn),
        "turn_waking" => agents::on_turn_waking(view, event, payload, turn),
        "provider_activity" => agents::on_provider_activity(view, event, payload, turn),
        "graph_task" => graph::on_graph_task(view, payload),
        "scope_revision_resolved" => conversation::on_scope_revision_resolved(view, payload),
        "graph_updated" => graph::on_graph_updated(view, payload),
        "plan_proposed" => plan::on_plan_proposed(view, payload),
        "plan_rejected" => plan::on_plan_rejected(view, payload),
        "plan_review" => plan::on_plan_review(view, payload),
        "plan_invalid" => plan::on_plan_invalid(view, payload),
        "task" if current_plan(view, event) => tasks::on_task(view, payload),
        "comment_replied" => mail::on_comment_replied(view, payload),
        "comment_forwarded" => mail::on_comment_forwarded(view, payload),
        "paused" => reviews::on_paused(view, payload),
        "approval_requested" => approvals::on_approval_requested(view, event, payload),
        "approval_resolved" => approvals::on_approval_resolved(view, payload),
        "approval_escalated" => approvals::on_approval_escalated(view, event, payload),
        "approval_mode_changed" => approvals::on_approval_mode_changed(view, payload),
        "check" => tasks::on_check(view, payload),
        "project_check" if current_plan(view, event) => {
            tasks::on_project_check(view, event, payload)
        }
        "integration" => tasks::on_integration(view, payload),
        "task_recovery" => tasks::on_task_recovery(view, payload),
        "mail" if payload["kind"] != "copy" => mail::on_mail(view, event, payload),
        "mail_delivered" => mail::on_mail_delivered(view, payload),
        "mail_rejected" => mail::on_mail_rejected(view, payload),
        "audit" => reviews::on_audit(view, payload),
        "code_review" => reviews::on_code_review(view, payload),
        "code_review_requested" => reviews::on_review_requested(view, event, payload),
        "code_review_progress" => reviews::on_review_progress(view, payload),
        "code_review_work" => review_work::on_review_work(view, payload),
        "code_review_summary" => reviews::on_written_summary(view, payload),
        "review_offered" => reviews::on_review_offered(view, event, payload),
        "review_offer_answered" => reviews::on_offer_answered(view),
        "comment" => mail::on_comment(view, payload),
        _ => {}
    }
    None
}

fn current_plan(view: &View, event: &Value) -> bool {
    event["plan_id"]
        .as_str()
        .is_none_or(|plan| Some(plan) == view.plan.as_deref())
}

fn event_text<'a>(payload: &'a Value, name: &str) -> &'a str {
    payload[name].as_str().unwrap_or_default()
}

/// Arrival key of the event being projected: the sequence the daemon assigned.
/// An event without a sequence reuses the last sequence this view projected,
/// so it keeps the position of the event it arrived with rather than jumping.
pub(super) fn arrival_seq(view: &View, event: &Value) -> u64 {
    event["seq"].as_u64().unwrap_or(view.after)
}

#[cfg(test)]
mod check_tests;
