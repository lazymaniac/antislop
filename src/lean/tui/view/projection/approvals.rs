use super::*;
use serde_json::Value;

pub(super) fn on_approval_requested(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let options = payload["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|option| {
            let field = |name: &str| option[name].as_str().unwrap_or_default().to_owned();
            (field("id"), field("label"), field("decision"))
        })
        .collect();
    let request = text("request");
    let pending = PendingApproval {
        seq: arrival_seq(view, event),
        request,
        role: text("role"),
        provider: text("provider"),
        summary: text("summary"),
        orchestrator: payload["decider"] == "orchestrator",
        options,
    };
    match view
        .approvals
        .iter_mut()
        .find(|seen| seen.request == pending.request)
    {
        // A re-published dialog is the same decision: refresh its text but
        // keep the arrival position the user first saw it at.
        Some(seen) => {
            *seen = PendingApproval {
                seq: seen.seq,
                ..pending
            }
        }
        None => view.approvals.push(pending),
    }
}

pub(super) fn on_approval_resolved(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let request = payload["request"].as_str().unwrap_or_default();
    view.approvals.retain(|pending| pending.request != request);
}

pub(super) fn on_approval_escalated(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let request = payload["request"].as_str().unwrap_or_default();
    let seq = arrival_seq(view, event);
    for pending in &mut view.approvals {
        if pending.request == request {
            pending.orchestrator = false;
            // The user became responsible at this event, so the dialog enters
            // the decision queue at this position, not at its original request.
            pending.seq = seq;
        }
    }
}

pub(super) fn on_approval_mode_changed(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    view.autonomous = matches!(payload["mode"].as_str(), Some("autonomous" | "automatic"));
}
