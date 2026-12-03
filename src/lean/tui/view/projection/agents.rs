use super::*;
use serde_json::Value;

pub(super) fn on_agent_final(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    if let crate::lean::turn_result::TurnResult::Plan { document, .. } =
        crate::lean::turn_result::TurnResult::decode(&text("text"))
    {
        view.plan_preview = Some(clean(&document));
    }
}

pub(super) fn on_turn_queued(view: &mut View, _: &Value, payload: &Value, _: String, turn: &str) {
    let key = view.agent_key(payload["role"].as_str().unwrap_or_default());
    let agent = view.agents.entry(key.clone()).or_default();
    agent.running = false;
    agent.started_ms = None;
    agent.last_provider_progress_ms = None;
    agent.provider = payload["provider"].as_str().unwrap_or_default().to_owned();
    agent.activity = "waiting for execution".into();
    view.roles.insert(turn.to_owned(), key.clone());
    if matches!(
        key.as_str(),
        ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR
    ) {
        remember_action_turn(view, turn, payload);
        view.activity = Some("orchestrator is waiting for execution…".into());
    }
}

pub(super) fn on_turn_started(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    let key = view.agent_key(&text("role"));
    let provider = text("provider");
    if matches!(
        key.as_str(),
        ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR
    ) && !turn.is_empty()
    {
        // Older histories can start a turn without a preceding queue event.
        remember_action_turn(view, turn, payload);
        view.untagged_pr_turns.insert(turn.to_owned());
    }
    start_role_activity(view, &key, &provider, payload, turn);
    record_agent_start(view, &key, &provider, event, payload, turn);
}

fn remember_action_turn(view: &mut View, turn: &str, payload: &Value) {
    if turn.is_empty() {
        return;
    }
    // The orchestrator snapshots inputs before it appends the queue event.
    // Event order alone cannot establish which requests were in that snapshot.
    let messages = payload["action_messages"].as_array();
    view.session_action_turns
        .entry(turn.to_owned())
        .or_insert_with(|| SessionActionTurn {
            completion: view.latest_completion,
            queued_at: view.after,
            requests: messages.map(|messages| {
                let messages: std::collections::HashSet<_> =
                    messages.iter().filter_map(Value::as_u64).collect();
                view.session_action_origins
                    .iter()
                    .map(|(action, origins)| {
                        let eligible = origins
                            .iter()
                            .copied()
                            .filter(|origin| messages.contains(&origin.message))
                            .collect();
                        (*action, eligible)
                    })
                    .collect()
            }),
        });
}

fn start_role_activity(view: &mut View, key: &str, provider: &str, payload: &Value, turn: &str) {
    if key == AUDITOR {
        view.audit_error = None;
    }
    if matches!(key, ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR) {
        let comments: Vec<_> = payload["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        for id in &comments {
            view.comment_progress.insert(
                *id,
                CommentProgress {
                    state: "addressing".into(),
                    error: None,
                },
            );
        }
        view.comment_turns.insert(turn.to_owned(), comments);
        view.activity = Some(format!("orchestrator ({provider}) is working…"));
        view.advance_messages("sent", "delivered");
    } else if let Some(row) = view.row_of(key) {
        let who = key.split(':').next().unwrap_or_default();
        row.activity = format!("{who} ({provider})");
    }
}

fn record_agent_start(
    view: &mut View,
    key: &str,
    provider: &str,
    event: &Value,
    payload: &Value,
    turn: &str,
) {
    let agent = view.agents.entry(key.to_owned()).or_default();
    agent.branch = payload["branch"].as_str().map(clean_line);
    agent.provider = provider.to_owned();
    agent.model = payload["model"].as_str().map(str::to_owned);
    agent.effort = payload["effort"].as_str().map(str::to_owned);
    agent.running = true;
    agent.started_ms = event["created_ms"].as_i64().filter(|ms| *ms > 0);
    agent.last_provider_progress_ms = None;
    agent.activity = "starting turn".into();
    view.roles.insert(turn.to_owned(), key.to_owned());
}

pub(super) fn on_turn_finished(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    let failed = payload["status"] != "done";
    finish_session_action_turn(view, payload, &key, turn);
    if key == AUDITOR && failed {
        view.audit_error = Some(
            payload["error"]
                .as_str()
                .map(clean)
                .unwrap_or_else(|| "final audit interrupted".into()),
        );
    }
    if matches!(
        key.as_str(),
        ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR
    ) {
        finish_orchestrator(view, payload, turn, failed);
    } else if key == crate::lean::PLANNER && failed {
        report_planner_failure(view, payload);
    } else if let Some(row) = view.row_of(&key) {
        row.activity = if failed {
            format!("✗ {}", text("error"))
        } else {
            String::new()
        };
    }
    finish_agent_turn(view, &key, event, payload, failed);
}

fn finish_session_action_turn(view: &mut View, payload: &Value, key: &str, turn: &str) {
    let status = payload["status"].as_str();
    // A daemon-side PR call can outlive a provider failure or cancellation.
    if !matches!(status, Some("cancelled" | "failed")) {
        view.untagged_pr_turns.remove(turn);
    }
    if matches!(key, ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR)
        && matches!(status, Some("cancelled" | "interrupted"))
        && let Some(requests) = view
            .session_action_turns
            .get(turn)
            .and_then(|work| work.requests.as_ref())
    {
        // Expire only the requests observed by the interrupted turn.
        view.session_action_origins.retain(|action, origins| {
            if let Some(started) = requests.get(action) {
                origins.retain(|origin| !started.iter().any(|item| item.message == origin.message));
            }
            !origins.is_empty()
        });
    }
}

pub(super) fn on_provider_activity(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    _turn: &str,
) {
    let Some(agent) = view.agents.get_mut(&key).filter(|agent| agent.running) else {
        return;
    };
    if payload["state"] == "progress" {
        agent.last_provider_progress_ms = payload["at_ms"]
            .as_i64()
            .or_else(|| event["created_ms"].as_i64());
        return;
    }
    let Some(text) = payload["text"].as_str() else {
        return;
    };
    let text = clean_line(text);
    agent.activity = text.clone();
    if matches!(
        key.as_str(),
        ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR
    ) {
        view.activity = Some(text.clone());
    } else if let Some(row) = view.row_of(&key) {
        row.activity = text.clone();
    }
    view.system_card("Pi", text, crate::lean::tui::theme::Tone::Waiting);
}

fn finish_orchestrator(view: &mut View, payload: &Value, turn: &str, failed: bool) {
    view.activity = None;
    if !failed {
        view.advance_messages("delivered", "answered");
    }
    if let Some(comments) = view.comment_turns.remove(turn) {
        finish_comment_turn(view, comments, payload, failed);
    }
    if failed {
        report_orchestrator_failure(view, payload);
    }
}

fn finish_comment_turn(view: &mut View, comments: Vec<u64>, payload: &Value, failed: bool) {
    for id in comments {
        if view
            .comment_progress
            .get(&id)
            .is_some_and(|progress| progress.state == "queued")
        {
            continue;
        }
        view.comment_progress.insert(
            id,
            CommentProgress {
                state: if failed {
                    payload["status"].as_str().unwrap_or_default().to_owned()
                } else {
                    "addressed".into()
                },
                error: payload["error"].as_str().map(str::to_owned),
            },
        );
    }
}

fn report_orchestrator_failure(view: &mut View, payload: &Value) {
    let line = format!(
        "✗ orchestrator: {} — {}",
        payload["status"].as_str().unwrap_or_default(),
        payload["error"].as_str().unwrap_or_default()
    );
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::RED),
        line.clone(),
    );
    view.system_card("Orchestrator", line, crate::lean::tui::theme::Tone::Failed);
}

fn report_planner_failure(view: &mut View, payload: &Value) {
    let line = format!(
        "✗ planner: {} — {}",
        payload["status"].as_str().unwrap_or_default(),
        payload["error"].as_str().unwrap_or_default()
    );
    view.push(
        Style::default().fg(crate::lean::tui::theme::ayu::RED),
        line.clone(),
    );
    view.system_card("Planner", line, crate::lean::tui::theme::Tone::Failed);
}

fn finish_agent_turn(view: &mut View, key: &str, event: &Value, payload: &Value, failed: bool) {
    if !key.is_empty() {
        let outcome = turn_outcome(payload, failed);
        let agent = view.agents.entry(key.to_owned()).or_default();
        agent.running = false;
        agent.turns += 1;
        if let Some(prompt) = payload["prompt_bytes"].as_u64() {
            // About four bytes a token in English text and code.
            agent.estimated += 1;
            agent.estimated_in += prompt.div_ceil(4);
            agent.estimated_out += payload["answer_bytes"].as_u64().unwrap_or(0).div_ceil(4);
        }
        let ended = event["created_ms"].as_i64().filter(|ms| *ms > 0);
        if let (Some(start), Some(end)) = (agent.started_ms.take(), ended) {
            let took = end.saturating_sub(start).max(0) as u64;
            agent.busy_ms += took;
            agent.last_ms = Some(took);
        }
        agent.activity = outcome.clone();
    }
}

fn turn_outcome(payload: &Value, failed: bool) -> String {
    if failed {
        format!(
            "✗ {}: {}",
            payload["status"].as_str().unwrap_or_default(),
            payload["error"].as_str().unwrap_or_default()
        )
    } else {
        "✓ turn finished".into()
    }
}
