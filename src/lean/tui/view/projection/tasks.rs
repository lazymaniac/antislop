use super::*;
use crate::lean::tui::view::news::Outcome;
use serde_json::Value;

pub(super) fn on_task(view: &mut View, payload: &Value) {
    let id = clean_line(payload["id"].as_str().unwrap_or_default());
    let index = view.tasks.iter().position(|row| row.id == id);
    let Some(index) = index else {
        return;
    };
    if let Some(meta) = view.task_meta.get_mut(&id) {
        meta.retained = false;
    }
    let task_uuid = payload["task"].as_str().unwrap_or_default().to_owned();
    view.check_events += 1;
    view.task_check_events.insert(id.clone(), view.check_events);
    view.task_rows.insert(task_uuid.clone(), index);
    let progress = update_task_row(view, index, payload, &task_uuid);
    record_story(view, &id, &progress);
    report_task_reason(view, &id, &progress);
    if report_task_selection(view, &id, &progress, payload) {
        return;
    }
    if progress.status == "approved"
        && feedback_is_current(&payload["feedback"], progress.round)
        && let Some(message) = payload["feedback"]["integration"]["commit_message"]
            .as_str()
            .filter(|message| !message.trim().is_empty())
    {
        if (progress.previous_status.as_str(), progress.previous_round)
            != (progress.status.as_str(), progress.round)
        {
            view.system_card(
                &format!("Completed: {}", progress.title),
                format!("Commit: {}", bound(&clean(message), DETAIL_LIMIT)),
                crate::lean::tui::theme::Tone::Done,
            );
        }
        return;
    }
    view.report_progress(
        &id,
        &progress.title,
        (&progress.previous_status, progress.previous_round),
        (&progress.status, progress.round),
        progress.reason,
    );
}

fn record_story(view: &mut View, id: &str, progress: &TaskProgress) {
    let story = view.stories.entry(id.to_owned()).or_default();
    let came_back = story.stands(progress.round, &progress.status, progress.reason.as_deref());
    let approved =
        progress.status == status::APPROVED && progress.previous_status != status::APPROVED;
    let moment = match (approved, came_back) {
        (true, _) => Moment::Approved,
        (_, true) => Moment::SentBack,
        _ => {
            let stops = [status::NEEDS_USER, status::FAILED, status::COORDINATING];
            if progress.status != progress.previous_status
                && stops.contains(&progress.status.as_str())
            {
                view.note_outcome(id, Outcome::Stopped);
            }
            return;
        }
    };
    let outcome = match moment {
        Moment::Approved => Outcome::Approved,
        Moment::SentBack => Outcome::SentBack,
    };
    view.note_outcome(id, outcome);
    if let Some(at) = view.event_created_ms {
        view.moments.insert(id.to_owned(), (moment, at));
    }
}

fn report_task_selection(
    view: &mut View,
    id: &str,
    progress: &TaskProgress,
    payload: &Value,
) -> bool {
    if progress.status != "approved"
        || progress.previous_status == "approved"
        || !feedback_is_current(&payload["feedback"], progress.round)
        || !payload["feedback"]["selection"].is_object()
    {
        return false;
    }
    let selection = &payload["feedback"]["selection"];
    let field = |key: &str| {
        bound(
            &clean_line(selection[key].as_str().unwrap_or_default()),
            DETAIL_LIMIT,
        )
    };
    let target = view
        .task_meta
        .get(id)
        .and_then(|meta| meta.options_for.as_deref())
        .and_then(|target| view.tasks.iter().find(|task| task.id == target))
        .map(|task| task.title.as_str())
        .unwrap_or(&progress.title);
    view.system_card(
        &format!("Selected approach: {target}"),
        if selection["user_summary"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
        {
            field("user_summary")
        } else {
            format!("Chosen: {}", field("approach"))
        },
        crate::lean::tui::theme::Tone::Done,
    );
    true
}

struct TaskProgress {
    title: String,
    previous_status: String,
    previous_round: u64,
    status: String,
    round: u64,
    reason: Option<String>,
}

fn update_task_row(
    view: &mut View,
    index: usize,
    payload: &Value,
    task_uuid: &str,
) -> TaskProgress {
    let row = &mut view.tasks[index];
    let (previous_status, previous_round) = update_task_identity(row, payload, task_uuid);
    update_task_feedback(row, &payload["feedback"]);
    if let Some(scope) = payload["revision_token"].as_str() {
        row.revision_token = Some(scope.to_owned());
        view.conversation_revision_token = Some(scope.to_owned());
    }
    clear_finished_activity(row);
    // A task that starts over counts its rounds from the beginning.
    let checks = view.review_checks.get(&row.id);
    if checks.is_some_and(|checks| checks.round > row.round) {
        view.review_checks.remove(&row.id);
    }
    TaskProgress {
        title: row.title.clone(),
        previous_status,
        previous_round,
        status: row.status.clone(),
        round: row.round,
        reason: row.reason.clone(),
    }
}

fn update_task_identity(row: &mut TaskRow, payload: &Value, task_uuid: &str) -> (String, u64) {
    let previous = (row.status.clone(), row.round);
    row.uuid = Some(task_uuid.to_owned());
    row.status = clean_line(payload["status"].as_str().unwrap_or_default());
    row.round = payload["round"].as_u64().unwrap_or_default();
    // Recovery summaries need the complete daemon cause so users can inspect
    // failures that exceed the normal one-line detail budget. Individual
    // compact renderers can still bound the text at their display boundary.
    row.reason = payload["reason"].as_str().map(clean);
    previous
}

fn clear_finished_activity(row: &mut TaskRow) {
    // Checks belong to a working task; a stop or restart leaves no end event.
    if row.status != status::WORKING {
        row.check = None;
    }
    if status::finished(&row.status) {
        row.activity.clear();
    }
}

fn update_task_feedback(row: &mut TaskRow, feedback: &Value) {
    let fresh = feedback_is_current(feedback, row.round);
    let projected = if fresh {
        feedback["effect"]
            .as_str()
            .map(|effect| crate::lean::tasks::bound_cut(&clean_line(effect), EFFECT_LIMIT))
    } else {
        None
    };
    row.effect = projected.as_ref().map(|(text, _)| text.clone());
    row.effect_cut = projected.map(|(_, cut)| cut || feedback["effect_cut"] == true);
    row.obligations = if fresh && feedback["coverage"].is_object() {
        Some(bounded_coverage(&feedback["coverage"]))
    } else {
        None
    };
    row.integration = if fresh && feedback["integration"].is_object() {
        Some(bounded_landing(&feedback["integration"]))
    } else {
        None
    };
}

fn report_task_reason(view: &mut View, id: &str, progress: &TaskProgress) {
    if let Some(reason) = &progress.reason {
        let line = format!(
            "! {} {}: {} — {reason}",
            id,
            progress.title,
            status_label(&progress.status)
        );
        view.push(
            Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
            line,
        );
    }
}

pub(super) fn on_check(view: &mut View, event: &Value, payload: &Value, key: String, turn: &str) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.check_events += 1;
    if let Some(row) = view
        .task_rows
        .get(&text("task"))
        .and_then(|&index| view.tasks.get(index))
    {
        view.task_check_events
            .insert(row.id.clone(), view.check_events);
        let check = clean_line(&text("check"));
        if !check.is_empty() {
            let status = payload["status"].as_str().map(str::to_ascii_lowercase);
            let round = payload["round"].as_u64().unwrap_or(row.round);
            if let Some(status) = &status {
                let story = view.stories.entry(row.id.clone()).or_default();
                story.judge(round, &check, status);
            }
            let checks = view.review_checks.entry(row.id.clone()).or_default();
            checks.record(round, check, status);
        }
    }
}

pub(super) fn on_project_check(view: &mut View, event: &Value, payload: &Value) {
    let id = clean_line(payload["id"].as_str().unwrap_or_default());
    let Some(row) = view.tasks.iter_mut().find(|row| row.id == id) else {
        return;
    };
    let step = match payload["state"].as_str() {
        Some("waiting") => Some(CheckStep::Waiting),
        Some("running") => Some(CheckStep::Running {
            command: bound(
                &clean_line(payload["command"].as_str().unwrap_or_default()),
                DETAIL_LIMIT,
            ),
            position: payload["position"].as_u64().unwrap_or_default(),
            total: payload["total"].as_u64().unwrap_or_default(),
            at_base: payload["at_base"] == true,
            log: payload["log"].as_str().unwrap_or_default().into(),
        }),
        _ => None,
    };
    row.check = step.map(|step| ProjectCheck {
        step,
        since_ms: event["created_ms"].as_i64(),
    });
}

pub(super) fn on_integration(view: &mut View, payload: &Value) {
    let approved = payload["status"] == "approved";
    let title = clean_line(&format!(
        "[{}] {}",
        event_text(payload, "id"),
        event_text(payload, "title")
    ));
    // The landing line the row keeps is the bounded projection;
    // the full text lives in the task's report and in the mail,
    // so a cut here never loses evidence. Events written before
    // the daemon bounded details fold through the same cut.
    let detail = bound(&clean_line(&event_text(payload, "detail")), DETAIL_LIMIT);
    // Committed completions are announced by the authoritative task-state event.
    if !approved
        || !payload["commit_message"]
            .as_str()
            .is_some_and(|message| !message.trim().is_empty())
    {
        report_integration(view, &title, &detail, approved);
    }
    update_integration_row(view, payload, &detail);
}

fn report_integration(view: &mut View, title: &str, detail: &str, approved: bool) {
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: title.to_owned(),
        meta: if approved {
            "approved".into()
        } else {
            "review".into()
        },
        text: detail.to_owned(),
        tone: if approved {
            crate::lean::tui::theme::Tone::Done
        } else {
            crate::lean::tui::theme::Tone::Waiting
        },
    });
    view.push(
        if approved {
            dim()
        } else {
            Style::default().fg(crate::lean::tui::theme::ayu::YELLOW)
        },
        format!("· {title}: {detail}"),
    );
}

fn update_integration_row(view: &mut View, payload: &Value, detail: &str) {
    // The same landing reaches the row: a stopped integration
    // keeps its raw reason, and the detail rides along with any
    // outcome the task event reported.
    let id = clean_line(&event_text(payload, "id"));
    if let Some(row) = view.tasks.iter_mut().find(|row| row.id == id) {
        if payload["status"] == "needs_user" {
            row.reason = Some(detail.to_owned());
        }
        match row.integration.as_mut().filter(|v| v.is_object()) {
            Some(existing) => {
                existing["detail"] = serde_json::json!(detail);
                existing["source"] = serde_json::json!("integration");
            }
            None => {
                row.integration = Some(serde_json::json!({
                    "detail": detail,
                    "source": "integration",
                    "status": event_text(payload, "status"),
                }));
            }
        }
    }
}

pub(super) fn on_task_recovery(view: &mut View, payload: &Value) {
    // A recovery is announced as a `task` event with its feedback
    // plus this event with the action's own raw detail. The row
    // takes the bounded line; a retry also clears what the earlier
    // round showed, so nothing stale survives the new round.
    // Events written before the daemon bounded recovery details
    // fold through the same cut; the whole text stays in mail.
    let action = clean_line(&event_text(payload, "action"));
    let detail = bound(&clean_line(&event_text(payload, "detail")), DETAIL_LIMIT);
    let line = format!("· recovery · {action} · {detail}");
    view.push(dim(), line);
    let task = event_text(payload, "task");
    if let Some(&index) = view.task_rows.get(&task)
        && let Some(row) = view.tasks.get_mut(index)
    {
        update_recovery_row(row, &action, &detail, payload);
    }
}

fn update_recovery_row(row: &mut TaskRow, action: &str, detail: &str, payload: &Value) {
    let status = clean_line(&event_text(payload, "status"));
    if !status.is_empty() {
        row.status = status;
    }
    if status::finished(&row.status) {
        row.activity.clear();
    }
    if !detail.is_empty() {
        row.reason = Some(detail.to_owned());
    }
    if resets_card(action) {
        row.effect = None;
        row.effect_cut = None;
        row.obligations = None;
        row.integration = None;
    }
    apply_recovery_outcome(row, action, payload);
}

fn apply_recovery_outcome(row: &mut TaskRow, action: &str, payload: &Value) {
    let Some(outcome) = recovery_outcome(action) else {
        return;
    };
    let mut integration = row
        .integration
        .take()
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    integration["outcome"] = serde_json::json!(outcome);
    integration["source"] = serde_json::json!("recovery");
    if let Some(branch) = payload["branch"].as_str() {
        integration["branch"] = serde_json::json!(bound(&clean_line(branch), DETAIL_LIMIT));
    }
    row.integration = Some(integration);
}

fn event_text(payload: &Value, field: &str) -> String {
    payload[field].as_str().unwrap_or_default().to_owned()
}
