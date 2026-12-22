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

pub(super) fn on_interview_reframing(
    view: &mut View,
    _event: &Value,
    payload: &Value,
    _key: String,
    _turn: &str,
) {
    if let Some(text) = reframing_text(payload) {
        view.system_card(
            REFRAMING_HEADING,
            text,
            crate::lean::tui::theme::Tone::Active,
        );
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
    action_origin: ActionMessageOrigin,
) -> Option<SessionActionSettlement> {
    match payload["author"].as_str().unwrap_or_default() {
        // Shown by its `code_review` event.
        "code-review" => {}
        "user" => return record_user_message(view, event, payload, action_origin),
        "runtime" => record_runtime_message(view),
        ORCHESTRATOR if view.workflow_phase.as_deref() == Some("planning") => {}
        ORCHESTRATOR => record_agent_message(view, event, ORCHESTRATOR, payload),
        crate::lean::PLANNER | crate::lean::PLANNER_BLOCKER => {
            record_agent_message(view, event, crate::lean::PLANNER, payload)
        }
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
    hint: ActionMessageOrigin,
) -> Option<SessionActionSettlement> {
    let text = message_text(payload);
    let request = session_action_message(payload);
    // The comment event supplies the transcript card. Retain the message
    // identity to link subsequent turn and comment status events.
    if text.starts_with(crate::lean::COMMENT_PREFIX) {
        if let Some(message) = payload["seq"].as_u64().filter(|seq| *seq > 0) {
            view.comment_inputs.entry(message).or_insert(CommentInput {
                at: view.after,
                comments: HashMap::new(),
                answered: false,
                settled_at: None,
            });
        } else {
            view.latest_chat_input = view.after;
        }
        return None;
    }
    if request.is_none() {
        view.latest_chat_input = view.after;
    }
    update_user_message_state(view, payload, &text);
    let id = format!("m{}", view.after);
    let from_latest = request.is_none()
        || match hint {
            ActionMessageOrigin::Latest => true,
            ActionMessageOrigin::Completion(seq) => view.latest_completion == Some(seq),
            ActionMessageOrigin::Unconfirmed => false,
        };
    if from_latest {
        record_completion_continuation(view);
    } else {
        view.nonblocking_action_messages.insert(id.clone());
    }
    let accepted =
        request.and_then(|(action, message)| record_action_message(view, hint, action, message));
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
        id,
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

pub(in crate::lean::tui) fn session_action_message(
    payload: &Value,
) -> Option<(SessionActionKind, u64)> {
    if payload["author"] != "user" || payload["internal"] == true {
        return None;
    }
    let message = payload["seq"].as_u64().filter(|seq| *seq > 0)?;
    let action = SessionActionKind::from_request_text(payload["text"].as_str()?)?;
    Some((action, message))
}

fn record_completion_continuation(view: &mut View) {
    view.completion_history_after = view.completion_history_after.max(view.after);
    if let Some(completion) = view.latest_completion {
        // A follow-up can share a turn with an action request posted after
        // this completion. A delayed acknowledgement can still tie that
        // request to an earlier card.
        for origin in view.session_action_origins.values_mut().flatten() {
            if origin.requested_at <= completion {
                origin.state = ActionRequestState::Handled;
            }
        }
    }
}

fn record_action_message(
    view: &mut View,
    hint: ActionMessageOrigin,
    action: SessionActionKind,
    message: u64,
) -> Option<SessionActionSettlement> {
    let completion = match hint {
        ActionMessageOrigin::Latest => Some(view.latest_completion?),
        ActionMessageOrigin::Completion(seq) => Some(seq),
        ActionMessageOrigin::Unconfirmed => None,
    };
    let requested_at = view.after;
    let origin = SessionActionOrigin {
        completion,
        requested_at,
        message,
        state: ActionRequestState::Pending,
    };
    view.session_action_origins
        .entry(action)
        .or_default()
        .push(origin);
    if let Some(completion) = completion {
        let _ = view.record_session_action_result(
            completion,
            action,
            SessionActionResult::Queued { message },
            requested_at,
            ActionResultSource::PersistedRequest(Some(requested_at)),
        );
        Some(SessionActionSettlement {
            completion,
            action,
            requested_at,
            message,
        })
    } else {
        view.deferred_action_messages.insert(
            message,
            DeferredActionMessage {
                action,
                requested_at,
                latest_completion: view.latest_completion,
                outcome: None,
            },
        );
        None
    }
}

impl View {
    pub(in crate::lean::tui) fn deferred_action_messages(
        &self,
    ) -> impl Iterator<Item = (u64, SessionActionKind, u64, Option<u64>)> + '_ {
        self.deferred_action_messages
            .iter()
            .map(|(message, request)| {
                (
                    *message,
                    request.action,
                    request.requested_at,
                    request.latest_completion,
                )
            })
    }

    fn action_origin_completion(&self, origin: &SessionActionOrigin) -> Option<u64> {
        origin
            .completion
            .or_else(|| self.resolved_action_messages.get(&origin.message).copied())
    }

    pub(in crate::lean::tui) fn resolve_action_message(
        &mut self,
        completion: u64,
        action: SessionActionKind,
        message: u64,
    ) -> Option<SessionActionSettlement> {
        let deferred = self.deferred_action_messages.remove(&message)?;
        debug_assert_eq!(deferred.action, action);
        self.resolved_action_messages.insert(message, completion);
        if deferred.latest_completion == Some(completion) {
            self.nonblocking_action_messages
                .remove(&format!("m{}", deferred.requested_at));
            self.completion_history_after =
                self.completion_history_after.max(deferred.requested_at);
        }
        let (at, result) = deferred.outcome.unwrap_or((
            deferred.requested_at,
            SessionActionResult::Queued { message },
        ));
        let _ = self.record_session_action_result(
            completion,
            action,
            result,
            at,
            ActionResultSource::PersistedRequest(Some(deferred.requested_at)),
        );
        Some(SessionActionSettlement {
            completion,
            action,
            requested_at: deferred.requested_at,
            message,
        })
    }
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
) -> Option<SessionActionSettlement> {
    let result_value = payload.get("result").unwrap_or(payload);
    let result = serde_json::from_value::<SessionActionResult>(result_value.clone())
        .unwrap_or_else(|error| SessionActionResult::Failed {
            details: format!("Invalid session_action_result {result_value}: {error}"),
        });
    // The PR tool persists a flat result without an action field. Its
    // identity is independent of which option the user currently highlights.
    let explicit_action = payload
        .get("action")
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let action = explicit_action.unwrap_or(SessionActionKind::CreatePr);
    let result_turn = if turn.is_empty() && action == SessionActionKind::CreatePr {
        match legacy_pr_turn(view) {
            Ok(turn) => turn.map(str::to_owned),
            Err(()) => {
                view.show_session_action_result(action, &result);
                return None;
            }
        }
    } else {
        (!turn.is_empty()).then(|| turn.to_owned())
    };
    let legacy_direct_result =
        result_turn.is_none() && explicit_action.is_some() && payload.get("result").is_some();
    let work = result_turn
        .as_deref()
        .and_then(|turn| view.session_action_turns.get(turn));
    if result_turn.is_some() && work.is_none() {
        view.show_session_action_result(action, &result);
        return None;
    }
    let origin = match work {
        Some(work) => turn_action_origin(work, action),
        None => {
            let requests = view
                .session_action_origins
                .get(&action)
                .into_iter()
                .flatten()
                .filter(|origin| origin.state == ActionRequestState::Pending);
            let origin = unique_action_origin(requests);
            if !legacy_direct_result
                && matches!(origin, Ok(Some(origin)) if
                    view.has_other_user_input_since_completion(origin.requested_at))
            {
                Err(())
            } else {
                origin
            }
        }
    };
    let Ok(origin) = origin else {
        view.show_session_action_result(action, &result);
        return None;
    };
    let completion = match origin {
        Some(origin) => view.action_origin_completion(&origin),
        None => match work {
            Some(work) => fallback_action_completion(view, work, action),
            None => view
                .latest_completion
                .or_else(|| view.completion_seq(&CompletionTarget::Latest)),
        },
    };
    let terminal = !matches!(result, SessionActionResult::Queued { .. });
    // Settling a request leaves its turn eligible for another flat result
    // from a concurrent call.
    if terminal
        && let Some(origin) = origin
        && let std::collections::hash_map::Entry::Occupied(mut active) =
            view.session_action_origins.entry(action)
    {
        active
            .get_mut()
            .retain(|request| request.message != origin.message);
        if active.get().is_empty() {
            active.remove();
        }
    }
    if let Some(completion) = completion {
        // Older structured results can name the action directly without a
        // request message. A flat result placed by fallback has no such link
        // to an in-flight submission on this card.
        let source = if origin.is_some() || legacy_direct_result {
            ActionResultSource::PersistedRequest(origin.map(|origin| origin.requested_at))
        } else {
            ActionResultSource::PersistedFallback
        };
        if let Err(result) =
            view.record_session_action_result(completion, action, result, view.after, source)
        {
            view.show_session_action_result(action, &result);
            return None;
        }
        // Fallback placement can display a chat action, but settling a local
        // submission requires the persisted request that produced the result.
        let origin = origin.filter(|_| terminal)?;
        return Some(SessionActionSettlement {
            completion,
            action,
            requested_at: origin.requested_at,
            message: origin.message,
        });
    }
    // The outcome is authoritative even while its completion is unknown.
    // Keep the transcript entry at the event's position when a reply later
    // lets the card display the outcome too.
    view.show_session_action_result(action, &result);
    if let Some(deferred) =
        origin.and_then(|origin| view.deferred_action_messages.get_mut(&origin.message))
    {
        deferred.outcome = Some((view.after, result));
    }
    None
}

fn fallback_action_completion(
    view: &View,
    work: &SessionActionTurn,
    action: SessionActionKind,
) -> Option<u64> {
    let completion = work.completion?;
    // A result without a matching input cannot replace another request
    // on the card, regardless of when that request's event was appended.
    let recorded_request = view
        .persisted_action_seqs
        .get(&(completion, action))
        .is_some_and(|&(_, source)| matches!(source, ActionResultSource::PersistedRequest(_)));
    let outstanding_request = view
        .session_action_origins
        .get(&action)
        .into_iter()
        .flatten()
        .any(|origin| {
            origin.state == ActionRequestState::Pending
                && view
                    .action_origin_completion(origin)
                    .is_none_or(|seq| seq == completion)
        });
    (!recorded_request && !outstanding_request).then_some(completion)
}

fn turn_action_origin(
    work: &SessionActionTurn,
    action: SessionActionKind,
) -> Result<Option<SessionActionOrigin>, ()> {
    work.requests.get(&action).copied().transpose()
}

fn unique_action_origin<'a>(
    mut requests: impl Iterator<Item = &'a SessionActionOrigin>,
) -> Result<Option<SessionActionOrigin>, ()> {
    let origin = requests.next().copied();
    if requests.next().is_some() {
        return Err(());
    }
    Ok(origin)
}

fn legacy_pr_turn(view: &View) -> Result<Option<&str>, ()> {
    let mut agreed = None;
    for turn in &view.untagged_pr_turns {
        let work = &view.session_action_turns[turn];
        let origin = turn_action_origin(work, SessionActionKind::CreatePr)?;
        let candidate = origin.map_or(Err(work.completion), |origin| Ok(origin.message));
        if agreed.is_some_and(|(_, prior, _)| prior != candidate) {
            return Err(());
        }
        if agreed.is_none_or(|(_, _, queued_at)| work.queued_at < queued_at) {
            agreed = Some((turn.as_str(), candidate, work.queued_at));
        }
    }
    Ok(agreed.map(|(turn, _, _)| turn))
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
