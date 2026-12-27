use super::*;
use serde_json::Value;

pub(super) fn on_plan_proposed(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    view.plan_preview = None;
    view.requirements_progress = Some(if payload["automatic"] == true {
        (false, "Reviewed plan starts automatically.".into())
    } else if payload["review"]["approved"] == true {
        (false, "Plan reviewed; waiting for your acceptance.".into())
    } else if let Some(error) = payload["review"]["error"].as_str() {
        (true, format!("Plan review failed: {error}"))
    } else if let Some(reason) = payload["waiting"].as_str() {
        (true, format!("Plan could not start: {reason}"))
    } else {
        (false, "Plan received.".into())
    });
    let preserve_live_graph =
        payload["scope_revision"].is_string() && payload["plan"].as_str() == view.plan.as_deref();
    view.pending_scope_revision = payload["scope_revision"].is_string();
    let scope = payload["scope"]["summary"].as_str();
    view.learn_goal(scope.unwrap_or_default());
    view.plan = payload["plan"].as_str().map(str::to_owned);
    view.plan_head_revision = payload["base_revision"].as_i64().unwrap_or(0);
    view.plan_doc = payload["document"].as_str().unwrap_or_default().to_owned();
    if !preserve_live_graph {
        view.audit_error = None;
        view.tasks = proposed_tasks(payload);
        view.task_meta = proposed_task_meta(payload);
        fill_parallel_fallback(view, payload);
        reset_plan_agents(view);
    }
    append_plan_review(view, payload);
    publish_plan_summary(view, payload);
}

pub(super) fn proposed_tasks(payload: &Value) -> Vec<TaskRow> {
    payload["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|task| {
            let id = task["id"].as_str().unwrap_or_default();
            let mut row = proposed_task(task, &payload["parallel"][id]);
            if let Some(kept) = payload["retained_tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|kept| kept["id"] == id)
            {
                row.status = "approved".into();
                row.round = kept["round"].as_u64().unwrap_or_default();
                row.uuid = kept["source"].as_str().map(str::to_owned);
                row.activity.clear();
            }
            row
        })
        .collect()
}

pub(super) fn extract_task_meta(task: &Value) -> TaskMeta {
    TaskMeta {
        retained: false,
        deferred: task["deferred"].as_bool().unwrap_or(false),
        integration_batch: task["integration_batch"].as_bool().unwrap_or(false),
        outputs: strings(&task["outputs"]),
        acceptance_criteria: serde_json::from_value(task["acceptance_criteria"].clone())
            .unwrap_or_default(),
        result_inputs: serde_json::from_value(task["result_inputs"].clone()).unwrap_or_default(),
        quality_gate: task["quality_gate"].as_bool().unwrap_or(false),
        options_for: task["options_for"].as_str().map(clean_line),
        open_decisions: serde_json::from_value(task["open_decisions"].clone()).unwrap_or_default(),
        planning_inputs: serde_json::from_value(task["planning_inputs"].clone())
            .unwrap_or_default(),
    }
}

pub(super) fn proposed_task_meta(payload: &Value) -> HashMap<String, TaskMeta> {
    payload["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|task| {
            let id = clean_line(task["id"].as_str()?);
            let mut meta = extract_task_meta(task);
            meta.retained = payload["retained_tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|kept| kept["id"] == id);
            Some((id, meta))
        })
        .collect()
}

fn proposed_task(task: &Value, peers: &Value) -> TaskRow {
    let line = |key| clean_line(task[key].as_str().unwrap_or_default());
    let optional = |key| task[key].as_str().map(clean_line);
    TaskRow {
        id: line("id"),
        uuid: None,
        title: line("title"),
        summary: task["summary"].as_str().map(|summary| {
            let text = clean(summary);
            if text.trim().is_empty() {
                String::new()
            } else {
                text
            }
        }),
        reviewer_summary: task["reviewer"]["summary"].as_str().map(clean_line),
        section: optional("section"),
        kind: line("kind"),
        goal: clean(task["goal"].as_str().unwrap_or_default()),
        depends_on: strings(&task["depends_on"]),
        parallel_with: strings(peers),
        change_kind: serde_json::from_value(task["change_kind"].clone())
            .expect("plan task has a validated change_kind"),
        focus: clean_line(task["reviewer"]["focus"].as_str().unwrap_or_default()),
        risks: strings(&task["reviewer"]["risks"]),
        status: "proposed".into(),
        round: 0,
        activity: proposed_activity(task["change_kind"] != "none"),
        check: None,
        reason: None,
        revision_token: optional("revision_token"),
        effect: None,
        effect_cut: None,
        obligations: None,
        integration: None,
    }
}

fn proposed_activity(writes: bool) -> String {
    if writes {
        "modifies files".into()
    } else {
        String::new()
    }
}

pub(super) fn update_contract(row: &mut TaskRow, contract: TaskRow) {
    row.title = contract.title;
    row.summary = contract.summary;
    row.reviewer_summary = contract.reviewer_summary;
    row.section = contract.section;
    row.kind = contract.kind;
    row.goal = contract.goal;
    row.depends_on = contract.depends_on;
    row.parallel_with = contract.parallel_with;
    row.change_kind = contract.change_kind;
    row.focus = contract.focus;
    row.risks = contract.risks;
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(clean_line))
        .collect()
}

fn fill_parallel_fallback(view: &mut View, payload: &Value) {
    if !payload["parallel"].is_null() || view.tasks.len() < 2 {
        return;
    }
    let peers = crate::lean::tasks::peers_of(
        &view
            .tasks
            .iter()
            .map(|row| crate::lean::tasks::PeerNode {
                id: &row.id,
                depends_on: &row.depends_on,
            })
            .collect::<Vec<_>>(),
    );
    for row in &mut view.tasks {
        row.parallel_with = peers.get(&row.id).cloned().unwrap_or_default();
    }
}

fn reset_plan_agents(view: &mut View) {
    view.task_rows.clear();
    view.task_check_events.clear();
    view.review_checks.clear();
    view.stories.clear();
    view.moments.clear();
    view.agents
        .retain(|key, _| !key.starts_with("worker:") && !key.starts_with("reviewer:"));
    view.links.clear();
    view.mailbox.clear();
}

fn append_plan_review(view: &mut View, payload: &Value) {
    for line in crate::lean::cli::review_lines("plan reviewer", &payload["review"]) {
        view.push(
            Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
            line,
        );
    }
    let review = &payload["review"];
    if !review.is_null() {
        view.review(PLAN_REVIEWER, review);
    }
}

fn publish_plan_summary(view: &mut View, payload: &Value) {
    view.plan_revision_token = payload["revision_token"].as_str().map(str::to_owned);
    if let Some(scope) = &view.plan_revision_token {
        view.conversation_revision_token = Some(scope.clone());
    }
    let next = view
        .requirements_progress
        .as_ref()
        .map(|(_, text)| text.as_str())
        .unwrap_or_default();
    let summary = format!("Plan: {} tasks. {next}", view.tasks.len());
    view.cards.push(TranscriptCard::Plan {
        sent_at: view.event_created_ms,
        plan: view.plan.clone().unwrap_or_default(),
        tasks: view.tasks.len(),
        text: summary.clone(),
    });
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::YELLOW),
        summary,
    );
    view.push(Style::default(), "");
}

pub(super) fn on_plan_rejected(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    for task in &mut view.tasks {
        if task.status == "proposed" {
            task.status = "cancelled".into();
        }
    }
    for meta in view.task_meta.values_mut() {
        meta.retained = false;
    }
    let reason = text("reason");
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Plan rejected".into(),
        meta: String::new(),
        text: format!("✗ {reason}"),
        tone: crate::lean::tui::theme::Tone::Failed,
    });
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::RED),
        format!("✗ plan rejected: {reason}"),
    );
}

pub(super) fn on_plan_review(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.review(PLAN_REVIEWER, payload);
}

pub(super) fn on_plan_invalid(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    let err = text("error");
    if payload["retrying"] == true {
        view.requirements_progress =
            Some((false, "Correcting the plan format automatically.".into()));
        return;
    }
    report_plan_invalid(view, payload, err);
}

fn report_plan_invalid(view: &mut View, payload: &Value, err: String) {
    let err = if payload["retry"].as_str().is_some() {
        format!("{err}\n{}", payload["retry"].as_str().unwrap_or_default())
    } else {
        err
    };
    view.requirements_progress = Some((true, err.clone()));
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Plan rejected".into(),
        meta: String::new(),
        text: format!("✗ {err}"),
        tone: crate::lean::tui::theme::Tone::Failed,
    });
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::RED),
        format!("✗ plan rejected: {err}"),
    );
}
