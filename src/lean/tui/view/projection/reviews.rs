use super::*;
use crate::lean::cli::summary_card;
use serde_json::Value;

pub(super) fn on_review_offered(view: &mut View, event: &Value, payload: &Value) {
    let size = |name: &str| payload[name].as_u64().unwrap_or_default();
    view.review_offer = Some(ReviewOffer {
        seq: arrival_seq(view, event),
        files: size("files"),
        lines: size("lines"),
    });
}

pub(super) fn on_offer_answered(view: &mut View) {
    view.review_offer = None;
}

pub(super) fn on_paused(view: &mut View, payload: &Value) {
    view.paused = payload["paused"] == true;
    let txt = if view.paused {
        "⏸ paused: new steps wait (space continues)"
    } else {
        "▶ resumed"
    };
    view.system_card("Pause", txt.into(), crate::lean::tui::theme::Tone::Waiting);
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
        txt,
    );
}

pub(super) fn on_notice(view: &mut View, payload: &Value) {
    let txt = event_text(payload, "text");
    view.system_card(
        "Notice",
        txt.to_owned(),
        crate::lean::tui::theme::Tone::Waiting,
    );
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
        format!("⚠ {txt}"),
    );
}

pub(super) fn on_audit(view: &mut View, payload: &Value) {
    if payload["plan"]
        .as_str()
        .is_none_or(|plan| Some(plan) == view.plan.as_deref())
    {
        view.audit_error = payload["error"].as_str().map(clean);
        view.audit_outcome = payload["findings"].is_array().then(|| {
            serde_json::json!({
                "approved": payload["approved"],
                "findings": payload["findings"],
            })
        });
    }
    let lines = crate::lean::cli::review_lines("audit", payload);
    for line in &lines {
        view.push(
            Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
            line.clone(),
        );
    }
    let tone = if payload["approved"] == true {
        crate::lean::tui::theme::Tone::Done
    } else {
        crate::lean::tui::theme::Tone::Waiting
    };
    view.system_card("Audit", lines.join("\n"), tone);
    view.review(AUDITOR, payload);
}

pub(super) fn on_code_review(view: &mut View, payload: &Value) {
    let task = event_text(payload, "id");
    if payload["status"] == "running" {
        view.push(dim(), format!("· code review {task} in progress"));
    } else {
        let who = format!("code review {task}");
        let lines = crate::lean::cli::review_lines(&who, payload);
        for line in &lines {
            view.push(
                Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
                line.clone(),
            );
        }
        view.system_card(
            &format!("Code review {task}"),
            lines.join("\n"),
            crate::lean::tui::theme::Tone::Waiting,
        );
        view.reviews.insert(format!("worker:{task}"), lines);
    }
}

pub(super) fn on_written_summary(view: &mut View, payload: &Value) {
    use crate::lean::tui::theme::Tone;
    let Some((title, text)) = summary_card(payload) else {
        return;
    };
    let tone = match payload["error"].is_null() {
        true => Tone::Done,
        false => Tone::Waiting,
    };
    view.system_card(&title, text, tone);
}
