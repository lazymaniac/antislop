use super::*;
use crate::lean::daemon::{SessionActionKind, SessionActionResult};
use serde_json::Value;

pub(super) fn on_user_decision_requested(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    if let Ok(question) =
        serde_json::from_value::<crate::lean::interview::Question>(payload.clone())
    {
        view.scope_confirmation_summary = None;
        view.user_decision = true;
        view.system_card(
            "Decision required",
            question.transcript(),
            crate::lean::tui::theme::Tone::Waiting,
        );
        view.interview_question = Some((view.after, question));
    }
}

pub(super) fn on_scope_confirmation_requested(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    if let Some(summary) = payload["summary"].as_str() {
        view.scope_confirmation_summary = Some(summary.to_owned());
    }
}

pub(super) fn on_interview_question(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    if let Ok(question) =
        serde_json::from_value::<crate::lean::interview::Question>(payload.clone())
        && (2..=6).contains(&question.options.len())
    {
        view.interview_question = Some((view.after, question));
        view.user_decision = false;
        view.requirements_summary.clear();
    }
}

pub(super) fn on_session_started(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.session_branch = payload["branch"].as_str().map(clean_line);
}

pub(super) fn on_team_selected(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    if let Some(name) = payload["team"].as_str()
        && let Ok(team) = crate::lean::tasks::Team::parse(name)
    {
        view.team = Some(team);
        view.team_recommended = payload["origin"] == "planner";
        view.team_reason = payload["reason"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
    }
}

pub(super) fn on_planning_progress(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.requirements_progress = Some((false, text("text")));
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Planning".into(),
        meta: String::new(),
        tone: crate::lean::tui::theme::Tone::Active,
        text: text("text"),
    });
    view.push(dim(), text("text"));
}

pub(super) fn on_workflow(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    view.workflow_phase = Some(text("phase"));
    view.workflow_sent_at = event["created_ms"].as_i64();
    if view.workflow_phase.as_deref() != Some("interview") && !view.user_decision {
        view.interview_question = None;
    }
    if payload["summary"].is_string() {
        view.requirements_summary = if payload["upto_message"]
            .as_u64()
            .is_some_and(|upto| upto < view.latest_user_message)
        {
            String::new()
        } else {
            text("summary")
        };
    }
}

pub(super) fn on_message(
    _view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let _ = (event, &key, turn, &text);
    {};
}

pub(super) fn on_transcript_message(
    view: &mut View,
    event: &Value,
    payload: &Value,
) -> Option<(u64, SessionActionKind)> {
    match payload["author"].as_str().unwrap_or_default() {
        // Shown by their `comment` and `code_review` events.
        "user" if message_text(payload).starts_with(crate::lean::COMMENT_PREFIX) => {}
        "code-review" => {}
        "user" => return record_user_message(view, event, payload),
        "runtime" => record_runtime_message(view),
        ORCHESTRATOR if view.workflow_phase.as_deref() == Some("planning") => {}
        ORCHESTRATOR => record_agent_message(view, event, ORCHESTRATOR, payload),
        _ => {}
    }
    None
}

fn message_text(payload: &Value) -> String {
    payload["text"].as_str().unwrap_or_default().to_owned()
}

fn record_user_message(
    view: &mut View,
    event: &Value,
    payload: &Value,
) -> Option<(u64, SessionActionKind)> {
    let text = message_text(payload);
    update_user_message_state(view, payload, &text);
    view.completion_history_after = view.completion_history_after.max(view.after);
    let completion = view.latest_completion;
    if let Some(completion) = completion {
        // A message after a newer completion starts work from that card. A
        // prior action can still finish after a completion without a message.
        view.session_action_origins
            .retain(|_, origin| origin.completion == completion);
    }
    // The daemon records a user message before acknowledging a session action.
    let accepted = SessionActionKind::from_request_text(&text).and_then(|action| {
        let completion = completion?;
        view.session_action_origins.insert(
            action,
            SessionActionOrigin {
                completion,
                requested_at: view.after,
            },
        );
        let message = payload["seq"].as_u64().filter(|seq| *seq > 0)?;
        view.set_session_action_result(
            CompletionTarget::Sequence(completion),
            action,
            SessionActionResult::Queued { message },
        );
        Some((completion, action))
    });
    let text = if let Some((heading, answer)) = text.split_once('\n')
        && heading
            .strip_prefix("Interview answer (")
            .and_then(|id| id.strip_suffix(')'))
            .is_some()
    {
        format!("Interview answer\n{answer}")
    } else {
        text
    };
    let message = MessageEntry {
        id: format!("m{}", view.after),
        sent_at: event["created_ms"].as_i64(),
        sender: "You".into(),
        target: "orchestrator".into(),
        text: text.clone(),
        state: "sent".into(),
        kind: "user".into(),
    };
    append_user_message(view, message, text);
    accepted
}

fn update_user_message_state(view: &mut View, payload: &Value, text: &str) {
    view.latest_user_message = payload["seq"].as_u64().unwrap_or(view.latest_user_message);
    if view.workflow_phase.as_deref() == Some("interview") && !view.user_decision {
        view.requirements_summary.clear();
    }
    if view.user_decision
        && view
            .interview_question
            .as_ref()
            .is_some_and(|(_, question)| {
                text.starts_with(&format!("Interview answer ({})\n", question.id))
            })
    {
        view.interview_question = None;
        view.user_decision = false;
        view.scope_confirmation_summary = None;
    }
}

fn append_user_message(view: &mut View, message: MessageEntry, text: String) {
    view.messages.push(message.clone());
    view.cards.push(TranscriptCard::Message(message));
    view.push(
        Style::default()
            .fg(crate::lean::tui::theme::ayu::BLUE)
            .add_modifier(Modifier::BOLD),
        "You",
    );
    view.push(Style::default(), text);
    view.push(Style::default(), "");
}

fn record_runtime_message(view: &mut View) {
    view.cards.push(TranscriptCard::System {
        sent_at: view.event_created_ms,
        title: "Runtime".into(),
        meta: String::new(),
        text: "· task results handed to orchestrator".into(),
        tone: crate::lean::tui::Tone::Queued,
    });
    view.push(dim(), "· task results handed to orchestrator");
    view.push(Style::default(), "");
}

fn record_agent_message(view: &mut View, event: &Value, author: &str, payload: &Value) {
    let display = match author {
        ORCHESTRATOR => "orchestrator",
        PLAN_REVIEWER => "plan reviewer",
        other => other,
    };
    let message = MessageEntry {
        id: format!("m{}", view.after),
        sent_at: event["created_ms"].as_i64(),
        sender: display.to_owned(),
        target: "You".into(),
        text: message_text(payload),
        state: "delivered".into(),
        kind: "agent".into(),
    };
    view.messages.push(message.clone());
    view.cards.push(TranscriptCard::Message(message));
    view.push(
        Style::default()
            .fg(crate::lean::tui::theme::ayu::GREEN)
            .add_modifier(Modifier::BOLD),
        display,
    );
    view.push(Style::default(), message_text(payload));
    view.push(Style::default(), "");
}

pub(super) fn on_scope_revision_resolved(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    view.pending_scope_revision = false;
    view.plan_revision_token = None;
    view.plan_doc = payload["document"].as_str().unwrap_or_default().into();
    let mut previous: HashMap<_, _> = std::mem::take(&mut view.tasks)
        .into_iter()
        .map(|row| (row.id.clone(), row))
        .collect();
    view.tasks = super::plan::proposed_tasks(payload)
        .into_iter()
        .map(|contract| {
            if let Some(mut row) = previous.remove(&contract.id) {
                super::plan::update_contract(&mut row, contract);
                row
            } else {
                TaskRow {
                    status: "queued".into(),
                    ..contract
                }
            }
        })
        .collect();
    view.task_meta = super::plan::proposed_task_meta(payload);
    view.task_rows = view
        .tasks
        .iter()
        .enumerate()
        .filter_map(|(index, row)| row.uuid.as_ref().map(|uuid| (uuid.clone(), index)))
        .collect();
    view.plan_head_revision = payload["revision"].as_i64().unwrap_or(0);
    view.requirements_progress = Some((
        false,
        if payload["accepted"] == true {
            "Scope amendment accepted."
        } else {
            "Scope amendment rejected; accepted plan preserved."
        }
        .into(),
    ));
}

pub(super) fn on_session_completed(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let branch = payload["branch"].as_str().map(clean_line);
    if let Some(branch) = &branch {
        view.session_branch = Some(branch.clone());
    }
    let summary = payload["summary"]
        .as_str()
        .map(clean_line)
        .unwrap_or_else(|| "Summary unavailable: completion event did not include one.".into());
    let seq = arrival_seq(view, event);
    view.completion_history_after = view.completion_history_after.max(seq);
    view.latest_completion = Some(seq);
    view.cards.push(TranscriptCard::Completion {
        sent_at: view.event_created_ms,
        seq,
        branch,
        summary,
        actions: [
            SessionActionKind::ContinueWork,
            SessionActionKind::CreatePr,
            SessionActionKind::MergeWithMain,
        ]
        .into_iter()
        .map(|kind| CompletionActionState { kind, result: None })
        .collect(),
        selected: 0,
        latest_result: None,
    });
}

pub(super) fn on_session_action_result(
    view: &mut View,
    payload: &Value,
    turn: &str,
) -> Option<(u64, SessionActionKind)> {
    let result_value = payload.get("result").unwrap_or(payload);
    let result = serde_json::from_value::<SessionActionResult>(result_value.clone())
        .unwrap_or_else(|error| SessionActionResult::Failed {
            details: format!("Invalid session_action_result {result_value}: {error}"),
        });
    // The PR tool persists a flat result without an action field. Its
    // identity is independent of which option the user currently highlights.
    let action = payload
        .get("action")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or(SessionActionKind::CreatePr);
    // Older PR events have no turn id. Until another turn starts, a PR
    // requested in the last cancelled turn can still finish independently.
    let result_turn = if turn.is_empty() && action == SessionActionKind::CreatePr {
        view.legacy_pr_turn.as_deref().unwrap_or_default()
    } else {
        turn
    };
    let work = view.session_action_turns.get(result_turn);
    // A persisted request keeps its origin even if the RPC reply is lost.
    let completion = work
        .map(|work| {
            work.requests
                .get(&action)
                .map_or(work.completion, |origin| origin.completion)
        })
        .or_else(|| {
            view.session_action_origins
                .get(&action)
                .map(|origin| origin.completion)
        })
        .or_else(|| view.completion_seq(&CompletionTarget::Latest))?;
    let requested_through = work.map_or(view.after, |work| work.started_at);
    let retire_request = view
        .session_action_origins
        .get(&action)
        .is_some_and(|origin| {
            origin.completion == completion && origin.requested_at <= requested_through
        });
    let retire_legacy_pr = action == SessionActionKind::CreatePr
        && view.legacy_pr_turn.as_deref() == Some(result_turn);
    let terminal = !matches!(result, SessionActionResult::Queued { .. });
    view.set_session_action_result(CompletionTarget::Sequence(completion), action, result);
    if !terminal {
        return None;
    }
    if retire_request {
        view.session_action_origins.remove(&action);
    }
    if retire_legacy_pr {
        view.legacy_pr_turn = None;
    }
    Some((completion, action))
}

pub(super) fn on_session_finalizing(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    let branch = payload["branch"]
        .as_str()
        .map(|branch| format!("\nFinal branch: {}", clean_line(branch)))
        .unwrap_or_default();
    view.system_card("Finalizing session", format!("All tasks and the final audit passed.{branch}\nSaving the result and removing temporary worktrees, task branches and agent processes."), crate::lean::tui::theme::Tone::Active);
}
