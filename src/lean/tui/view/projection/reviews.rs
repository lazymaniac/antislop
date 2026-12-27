use super::*;
use serde_json::Value;

pub(super) fn on_review_offered(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let size = |name: &str| payload[name].as_u64().unwrap_or_default();
    view.review_offer = Some(ReviewOffer {
        seq: arrival_seq(view, event),
        files: size("files"),
        lines: size("lines"),
    });
}

pub(super) fn on_offer_answered(
    view: &mut View,
    _event: &Value,
    _payload: &Value,
    _key: String,
    _turn: &str,
) {
    view.review_offer = None;
}

pub(super) fn on_paused(view: &mut View, event: &Value, payload: &Value, key: String, turn: &str) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.paused = payload["paused"] == true;
    let txt = if view.paused {
        "⏸ paused: new steps wait (space continues)"
    } else {
        "▶ resumed"
    };
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Pause".into(),
        meta: String::new(),
        text: txt.into(),
        tone: crate::lean::tui::theme::Tone::Waiting,
    });
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
        txt,
    );
}

pub(super) fn on_notice(view: &mut View, event: &Value, payload: &Value, key: String, turn: &str) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    let txt = text("text");
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Notice".into(),
        meta: String::new(),
        text: txt.clone(),
        tone: crate::lean::tui::theme::Tone::Waiting,
    });
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
        format!("⚠ {txt}"),
    );
}

pub(super) fn on_audit(view: &mut View, event: &Value, payload: &Value, key: String, turn: &str) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    if payload["plan"]
        .as_str()
        .is_none_or(|plan| Some(plan) == view.plan.as_deref())
    {
        view.audit_error = payload["error"].as_str().map(clean);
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

pub(super) fn on_code_review(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    let task = text("id");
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
