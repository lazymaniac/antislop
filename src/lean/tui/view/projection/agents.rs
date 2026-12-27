use super::*;
use crate::lean::{COMMENT_ORCHESTRATOR, PLANNER, tui::theme::Tone};
use serde_json::Value;

mod checks;

pub(super) fn on_agent_final(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    use crate::lean::turn_result::TurnResult;
    /// Several times the effect a card shows, and still a few sentences.
    const HANDOVER_LIMIT: usize = 1_000;
    let _ = (event, turn);
    let result = TurnResult::decode(payload["text"].as_str().unwrap_or_default());
    if let Some((task, true)) = crate::lean::task_role(&key) {
        if let TurnResult::Review { verdict, .. } = result
            && let Some(row) = view.tasks.iter().find(|row| row.id == task)
        {
            let story = view.stories.entry(task.to_owned()).or_default();
            story.explain(row.round, &verdict.findings);
        }
        return;
    }
    match (result, key.strip_prefix("worker:")) {
        (TurnResult::Completed { summary, .. }, Some(task)) => {
            let told = crate::lean::tasks::told_to_user(&summary);
            let summary = crate::lean::tasks::bound(&clean_line(told), HANDOVER_LIMIT);
            view.handovers.insert(task.to_owned(), summary);
        }
        (TurnResult::Plan { document, .. }, None) => {
            view.plan_preview = Some(clean(&document));
        }
        _ => {}
    }
}

fn record_newest_attempt(view: &mut View, payload: &Value, turn: &str) {
    if let Some((family, attempt)) = planning_attempt(payload, turn) {
        view.newest_planning_attempts.insert(family, attempt);
    }
}

fn planning_attempt(payload: &Value, turn: &str) -> Option<(String, PlanningAttempt)> {
    let role = payload["role"].as_str()?;
    let attempt = PlanningAttempt {
        role: role.to_owned(),
        turn: turn.to_owned(),
    };
    Some((planning_family(role)?.to_owned(), attempt))
}

pub(super) fn on_turn_queued(view: &mut View, _: &Value, payload: &Value, _: String, turn: &str) {
    record_newest_attempt(view, payload, turn);
    let role = payload["role"].as_str().unwrap_or_default();
    let key = view.agent_key(role);
    view.roles.insert(turn.to_owned(), key.clone());
    if is_check_role(&key) {
        return;
    }
    if is_planning_family(&key) {
        queue_planning_attempt(view, &key, role, payload, turn);
        return;
    }
    let agent = view.agents.entry(key.clone()).or_default();
    agent.running = false;
    agent.parked = None;
    agent.started_ms = None;
    agent.last_provider_progress_ms = None;
    agent.provider = payload["provider"].as_str().unwrap_or_default().to_owned();
    agent.profile = turn_profile(&view.successor_profiles, payload, turn);
    agent.activity = "waiting for execution".into();
    if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        remember_action_turn(view, turn, payload);
        view.activity = Some("orchestrator is waiting for execution…".into());
    }
}

fn queue_planning_attempt(view: &mut View, family: &str, role: &str, payload: &Value, turn: &str) {
    let attempt = LivePlanningAttempt {
        turn: turn.to_owned(),
        role: role.to_owned(),
        started: false,
        started_ms: None,
        parked: None,
        provider: payload["provider"].as_str().unwrap_or_default().to_owned(),
        profile: turn_profile(&view.successor_profiles, payload, turn),
        model: None,
        effort: None,
        branch: None,
        activity: "waiting for execution".into(),
    };
    upsert_planning_attempt(view, family, attempt);
}

fn upsert_planning_attempt(view: &mut View, family: &str, attempt: LivePlanningAttempt) {
    let state = view.planning_families.entry(family.to_owned()).or_default();
    match state.live.iter_mut().find(|live| live.turn == attempt.turn) {
        Some(live) if live.started && !attempt.started => {}
        Some(live) => *live = attempt,
        None => state.live.push(attempt),
    }
    sync_planning_agent(view, family, None);
}

pub(super) fn on_turn_started(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _: String,
    turn: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default().to_owned();
    let is_first_event_of_turn = !view.roles.contains_key(turn);
    if is_first_event_of_turn {
        record_newest_attempt(view, payload, turn);
    }
    let key = view.agent_key(&text("role"));
    let provider = text("provider");
    if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) && !turn.is_empty() {
        // A start may be the first event for this turn or carry exact membership.
        remember_action_turn(view, turn, payload);
        if view.pr_turn_interruption.is_some_and(|interrupted_at| {
            view.session_action_turns[turn].queued_at > interrupted_at
        }) {
            // An admitted call can finish during shutdown. A fresh turn
            // confirms that the daemon responsible for those calls has gone.
            view.untagged_pr_turns.clear();
            view.pr_turn_interruption = None;
        }
        if let Some(comments) = payload["comments"].as_array() {
            remember_turn_comments(view, turn, comments);
        }
        view.untagged_pr_turns.insert(turn.to_owned());
    }
    start_role_activity(view, &key, &provider, payload, turn);
    record_agent_start(view, &key, &provider, event, payload, turn);
}

fn remember_action_turn(view: &mut View, turn: &str, payload: &Value) {
    let messages = payload["action_messages"].as_array();
    if turn.is_empty() || (messages.is_none() && view.session_action_turns.contains_key(turn)) {
        return;
    }
    // A queue event follows the prompt snapshot. For legacy turns, keep
    // competing inputs unless their settlement predates the action request.
    let completion = view.latest_completion;
    let first_request = view
        .session_action_origins
        .values()
        .filter_map(|origins| {
            origins.iter().find(|origin| match origin.state {
                ActionRequestState::Pending => true,
                ActionRequestState::Interrupted { .. } => {
                    origin.requested_at > completion.unwrap_or(0)
                }
                ActionRequestState::Handled => false,
            })
        })
        .map(|origin| origin.requested_at)
        .min();
    let competing_input = messages.is_none()
        && view.has_other_user_input_since_completion(first_request.unwrap_or(view.after));
    let inputs = ActionTurnInputs {
        captured_at: view.after,
        recorded: messages.map(|messages| messages.iter().filter_map(Value::as_u64).collect()),
    };
    let legacy_comment = if first_request.is_none() {
        sole_comment_input(view)
    } else {
        None
    };
    let work = view
        .session_action_turns
        .entry(turn.to_owned())
        .or_insert_with(|| SessionActionTurn {
            completion,
            queued_at: view.after,
            requests: HashMap::new(),
            inputs: None,
            comment_inputs: legacy_comment.into_iter().collect(),
        });
    work.requests.clear();
    for (&action, origins) in &view.session_action_origins {
        let mut eligible = origins.iter().filter(|origin| {
            inputs.contains(origin, completion)
                && (!competing_input || origin.state == ActionRequestState::Pending)
        });
        if let Some(origin) = eligible.next() {
            let request = if competing_input || eligible.next().is_some() {
                Err(())
            } else {
                Ok(*origin)
            };
            work.requests.insert(action, request);
        }
    }
    work.inputs = (!competing_input).then_some(inputs);
}

fn sole_comment_input(view: &View) -> Option<u64> {
    let completion = view.latest_completion.unwrap_or(0);
    if view.latest_chat_input > completion {
        return None;
    }
    let mut unsettled = view
        .comment_inputs
        .iter()
        .filter(|(_, input)| input.settled_at.is_none());
    let (&message, input) = unsettled.next()?;
    (input.at > completion && !input.comments.is_empty() && unsettled.next().is_none())
        .then_some(message)
}

fn remember_turn_comments(view: &mut View, turn: &str, comments: &[Value]) {
    let work = view
        .session_action_turns
        .get_mut(turn)
        .expect("recorded turn");
    if comments.is_empty() {
        // The daemon lists open comments. A closed comment can still be the
        // sole submitted message in the prompt captured for this turn.
        work.comment_inputs.retain(|message| {
            view.comment_inputs[message]
                .comments
                .values()
                .all(|closed| *closed)
        });
        return;
    }
    let members: std::collections::HashSet<_> = comments.iter().filter_map(Value::as_u64).collect();
    let mut candidates = HashMap::new();
    for (&message, input) in &view.comment_inputs {
        if input.at < work.queued_at && input.settled_at.is_none() {
            for id in input.comments.keys().filter(|id| members.contains(id)) {
                candidates
                    .entry(*id)
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(message));
            }
        }
    }
    // Comment batches share one message. Membership for only part of the
    // batch cannot establish that the earlier turn consumed the whole input.
    work.comment_inputs = view
        .comment_inputs
        .iter()
        .filter(|&(&message, input)| {
            !input.comments.is_empty()
                && input
                    .comments
                    .keys()
                    .all(|id| candidates.get(id) == Some(&Some(message)))
        })
        .map(|(&message, _)| message)
        .collect();
}

fn start_role_activity(view: &mut View, key: &str, provider: &str, payload: &Value, turn: &str) {
    if key == AUDITOR {
        view.audit_error = None;
    }
    if matches!(key, ORCHESTRATOR | COMMENT_ORCHESTRATOR | PLANNER) {
        let comments: Vec<_> = payload["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        for id in &comments {
            if key == PLANNER
                && view
                    .comment_progress
                    .get(id)
                    .is_some_and(|progress| progress.state == "forwarded")
            {
                continue;
            }
            view.comment_progress.insert(
                *id,
                CommentProgress {
                    state: "addressing".into(),
                    error: None,
                },
            );
        }
        view.comment_turns.insert(turn.to_owned(), comments);
    }
    if matches!(key, ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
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
    let profile = turn_profile(&view.successor_profiles, payload, turn);
    view.roles.insert(turn.to_owned(), key.to_owned());
    if is_planning_family(key) {
        start_planning_attempt(view, key, provider, event, payload, turn);
        return;
    }
    let agent = view.agents.entry(key.to_owned()).or_default();
    agent.profile = profile;
    agent.branch = payload["branch"].as_str().map(clean_line);
    agent.provider = provider.to_owned();
    agent.model = payload["model"].as_str().map(str::to_owned);
    agent.effort = payload["effort"].as_str().map(str::to_owned);
    agent.running = true;
    agent.parked = None;
    agent.started_ms = event["created_ms"].as_i64().filter(|ms| *ms > 0);
    agent.last_provider_progress_ms = None;
    agent.activity = "starting turn".into();
}

fn start_planning_attempt(
    view: &mut View,
    family: &str,
    provider: &str,
    event: &Value,
    payload: &Value,
    turn: &str,
) {
    let attempt = LivePlanningAttempt {
        turn: turn.to_owned(),
        role: payload["role"].as_str().unwrap_or_default().to_owned(),
        started: true,
        started_ms: event["created_ms"].as_i64().filter(|ms| *ms > 0),
        parked: None,
        provider: provider.to_owned(),
        profile: turn_profile(&view.successor_profiles, payload, turn),
        model: payload["model"].as_str().map(str::to_owned),
        effort: payload["effort"].as_str().map(str::to_owned),
        branch: payload["branch"].as_str().map(clean_line),
        activity: "starting turn".into(),
    };
    upsert_planning_attempt(view, family, attempt);
}

fn sync_planning_agent(view: &mut View, family: &str, fallback_outcome: Option<String>) {
    let newest_turn = view
        .newest_planning_attempts
        .get(family)
        .map(|attempt| attempt.turn.clone());
    let state = view.planning_families.entry(family.to_owned()).or_default();
    let agent = view.agents.entry(family.to_owned()).or_default();
    let started = || state.live.iter().rev().filter(|attempt| attempt.started);
    // An attempt at work stands for the family before one that is parked.
    let active = started()
        .find(|attempt| attempt.parked.is_none())
        .or_else(|| started().next());
    if let Some(active) = active {
        let changed = state.displayed_turn.as_deref() != Some(active.turn.as_str());
        state.displayed_turn = Some(active.turn.clone());
        agent.running = active.parked.is_none();
        agent.parked = active.parked.clone();
        agent.started_ms = active.started_ms;
        agent.provider = active.provider.clone();
        agent.profile = active.profile.clone();
        agent.model = active.model.clone();
        agent.effort = active.effort.clone();
        agent.branch = active.branch.clone();
        agent.activity = active.activity.clone();
        if changed {
            agent.last_provider_progress_ms = None;
        }
        return;
    }
    state.displayed_turn = None;
    agent.running = false;
    agent.parked = None;
    agent.started_ms = None;
    agent.last_provider_progress_ms = None;
    if let Some(queued) = state.live.last() {
        agent.provider = queued.provider.clone();
        agent.profile = queued.profile.clone();
        agent.activity = "waiting for execution".into();
    } else if let Some((turn, outcome)) = &state.newest_outcome
        && newest_turn.as_deref() == Some(turn.as_str())
    {
        agent.activity = outcome.clone();
    } else if let Some(outcome) = fallback_outcome {
        agent.activity = outcome;
    }
}

pub(super) fn on_turn_parked(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _: String,
    turn: &str,
) {
    let label = format!(
        "parked — {}",
        park_reset_label(payload["reset_at_ms"].as_i64())
    );
    set_park_state(view, event, payload, turn, Some(label));
}

pub(super) fn on_turn_waking(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _: String,
    turn: &str,
) {
    set_park_state(view, event, payload, turn, None);
}

fn set_park_state(
    view: &mut View,
    event: &Value,
    payload: &Value,
    turn: &str,
    parked: Option<String>,
) {
    let key = view.agent_key(payload["role"].as_str().unwrap_or_default());
    if key.is_empty() {
        return;
    }
    let (activity, tone) = match &parked {
        Some(label) => (label.clone(), Tone::Waiting),
        None => ("resumed after provider limit".to_owned(), Tone::Active),
    };
    view.roles.insert(turn.to_owned(), key.clone());
    if is_planning_family(&key) {
        park_planning_attempt(view, &key, event, payload, turn, (parked, &activity));
    } else {
        let agent = view.agents.entry(key.clone()).or_default();
        agent.running = parked.is_none();
        agent.parked = parked;
        agent.last_provider_progress_ms = None;
        agent.activity = activity.clone();
    }
    let who = key.split(':').next().unwrap_or_default().to_owned();
    if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        view.activity = Some(format!("orchestrator {activity}"));
    } else if let Some(row) = view.row_of(&key) {
        row.activity = format!("{who} {activity}");
    }
    view.system_card(&who, format!("{key} {activity}"), tone);
}

/// A family runs several attempts at once, so each one parks for itself.
fn park_planning_attempt(
    view: &mut View,
    family: &str,
    event: &Value,
    payload: &Value,
    turn: &str,
    (parked, activity): (Option<String>, &str),
) {
    let position = |view: &View| {
        let state = view.planning_families.get(family)?;
        state.live.iter().position(|attempt| attempt.turn == turn)
    };
    if position(view).is_none() {
        let provider = view.agents.get(family).map(|agent| agent.provider.clone());
        let provider = provider.unwrap_or_default();
        start_planning_attempt(view, family, &provider, event, payload, turn);
    }
    if let Some(index) = position(view)
        && let Some(state) = view.planning_families.get_mut(family)
    {
        let attempt = &mut state.live[index];
        attempt.started = true;
        attempt.parked = parked;
        attempt.activity = activity.to_owned();
    }
    sync_planning_agent(view, family, None);
}

fn turn_profile(
    successors: &HashMap<String, String>,
    payload: &Value,
    turn: &str,
) -> Option<String> {
    successors
        .get(turn)
        .cloned()
        .or_else(|| payload["profile"].as_str().map(clean_line))
}

pub(super) fn on_agent_switched(
    view: &mut View,
    event: &Value,
    payload: &Value,
    _: String,
    _: &str,
) {
    let text = |name: &str| payload[name].as_str().unwrap_or_default();
    let key = view.agent_key(text("role"));
    let switch = AgentSwitch::read(payload);
    view.system_card(
        "Agent switched",
        switch.card(&agent_name(&key)),
        Tone::Waiting,
    );
    let line = bound(&switch.line(event["created_ms"].as_i64()), DETAIL_LIMIT);
    let profile = clean_line(text("to_profile"));
    if let Some(successor) = payload["to_turn"].as_str() {
        view.roles.insert(successor.to_owned(), key.clone());
        view.successor_profiles
            .insert(successor.to_owned(), profile.clone());
    }
    let agent = view.agents.entry(key.clone()).or_default();
    agent.provider = clean_line(text("to_provider"));
    agent.profile = Some(profile);
    agent.model = None;
    agent.effort = None;
    agent.activity = line.clone();
    if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        view.activity = Some(line);
    } else if let Some(row) = view.row_of(&key) {
        row.activity = line;
    }
}

pub(super) fn on_turn_finished(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let key = if key.is_empty() {
        payload["role"]
            .as_str()
            .and_then(planning_family)
            .map(str::to_owned)
            .unwrap_or(key)
    } else {
        key
    };
    let only_finish_of_newest_attempt =
        !view.roles.contains_key(turn) && view.live_planning_attempts(&key) == 0;
    if only_finish_of_newest_attempt {
        record_newest_attempt(view, payload, turn);
    }
    finish_session_action_turn(view, payload, &key, turn);
    if let Some(successor) = payload["switched_to"].as_str() {
        if let Some(comments) = view.comment_turns.remove(turn) {
            view.comment_turns.insert(successor.to_owned(), comments);
        }
        if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
            view.activity = None;
        }
        if is_planning_family(&key) {
            finish_planning_turn(view, &key, event, payload, turn, false);
        } else {
            finish_agent_turn(view, &key, event, payload, false);
        }
        return;
    }
    let failed = payload["status"] != "done";
    if key == AUDITOR && failed {
        view.audit_error = Some(
            payload["error"]
                .as_str()
                .map(clean)
                .unwrap_or_else(|| "final audit interrupted".into()),
        );
    }
    if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        finish_orchestrator(view, payload, failed);
    } else if key == PLANNER && failed {
        report_planner_failure(view, payload);
    } else if let Some(row) = view.row_of(&key) {
        row.activity = if failed {
            format!("✗ {}", payload["error"].as_str().unwrap_or_default())
        } else {
            String::new()
        };
    }
    if let Some(comments) = view.comment_turns.remove(turn) {
        finish_comment_turn(view, comments, payload, failed);
    }
    if is_planning_family(&key) {
        finish_planning_turn(view, &key, event, payload, turn, failed);
    } else {
        finish_agent_turn(view, &key, event, payload, failed);
    }
}

fn switched(payload: &Value) -> bool {
    payload["switched_to"].is_string()
}

fn finish_session_action_turn(view: &mut View, payload: &Value, key: &str, turn: &str) {
    let status = payload["status"].as_str();
    if status == Some("interrupted") {
        view.pr_turn_interruption = Some(view.after);
    }
    // The daemon records the prompt size before installing the tool handler.
    // Only an explicit null here rules out admission: even a normally finished
    // turn can have a PR call still running in a gateway request thread.
    let exited_before_prompt = payload.get("prompt_bytes").is_some_and(Value::is_null);
    if exited_before_prompt {
        view.untagged_pr_turns.remove(turn);
    }
    if switched(payload) || !matches!(key, ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
        return;
    }
    let Some(work) = view.session_action_turns.get_mut(turn) else {
        return;
    };
    if status == Some("done") {
        for message in &work.comment_inputs {
            if let Some(input) = view.comment_inputs.get_mut(message) {
                input.answered = true;
                input.settle(view.after);
            }
        }
    }
    let Some(inputs) = work.inputs.take() else {
        return;
    };
    let captured_origins = view
        .session_action_origins
        .iter_mut()
        .filter(|(action, _)| work.requests.contains_key(action))
        .flat_map(|(_, origins)| origins);
    for origin in captured_origins {
        if inputs.contains(origin, work.completion) {
            if status != Some("interrupted") {
                origin.state = ActionRequestState::Handled;
            } else if origin.state == ActionRequestState::Pending {
                // A restart can still consume this request. A stale
                // interruption must not reopen an already handled one.
                origin.state = ActionRequestState::Interrupted { since: view.after };
            }
        }
    }
}

pub(super) fn on_provider_activity(
    view: &mut View,
    event: &Value,
    payload: &Value,
    key: String,
    turn: &str,
) {
    let is_family = is_planning_family(&key);
    let is_displayed = !is_family
        || view
            .planning_families
            .get(&key)
            .and_then(|state| state.displayed_turn.as_deref())
            == Some(turn);
    if payload["state"] == "progress" {
        if !is_displayed {
            return;
        }
        let Some(agent) = view.agents.get_mut(&key).filter(|agent| agent.running) else {
            return;
        };
        agent.last_provider_progress_ms = payload["at_ms"]
            .as_i64()
            .or_else(|| event["created_ms"].as_i64());
        return;
    }
    let Some(text) = payload["text"].as_str() else {
        return;
    };
    let text = clean_line(text);
    let mut is_started_attempt = false;
    if is_family
        && let Some(attempt) = view
            .planning_families
            .get_mut(&key)
            .and_then(|state| state.live.iter_mut().find(|attempt| attempt.turn == turn))
    {
        attempt.activity = text.clone();
        is_started_attempt = attempt.started;
    }
    if is_displayed && let Some(agent) = view.agents.get_mut(&key).filter(|agent| agent.running) {
        agent.activity = text.clone();
        if matches!(key.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
            view.activity = Some(text.clone());
        } else if let Some(row) = view.row_of(&key) {
            row.activity = text.clone();
        }
    } else if !is_started_attempt {
        return;
    }
    view.system_card("Pi", text, crate::lean::tui::theme::Tone::Waiting);
}

fn finish_orchestrator(view: &mut View, payload: &Value, failed: bool) {
    view.activity = None;
    if !failed {
        view.advance_messages("delivered", "answered");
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
            .is_none_or(|progress| progress.state != "addressing")
        {
            continue;
        }
        view.comment_progress.insert(
            id,
            CommentProgress {
                state: if failed {
                    payload["status"].as_str().unwrap_or_default().to_owned()
                } else {
                    "open".into()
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

fn finish_planning_turn(
    view: &mut View,
    family: &str,
    event: &Value,
    payload: &Value,
    turn: &str,
    failed: bool,
) {
    let outcome = turn_outcome(payload, failed);
    let is_newest = view
        .newest_planning_attempts
        .get(family)
        .is_some_and(|attempt| attempt.turn == turn);
    let removed = view.planning_families.get_mut(family).and_then(|state| {
        let index = state.live.iter().position(|attempt| attempt.turn == turn)?;
        Some(state.live.remove(index))
    });
    if is_newest {
        view.planning_families
            .entry(family.to_owned())
            .or_default()
            .newest_outcome = Some((turn.to_owned(), outcome.clone()));
    }
    let agent = view.agents.entry(family.to_owned()).or_default();
    agent.turns += 1;
    record_usage_estimate(agent, payload);
    let ended = event["created_ms"].as_i64().filter(|ms| *ms > 0);
    if let (Some(start), Some(end)) = (removed.and_then(|attempt| attempt.started_ms), ended) {
        let took = end.saturating_sub(start).max(0) as u64;
        agent.busy_ms += took;
        agent.last_ms = Some(took);
    }
    sync_planning_agent(view, family, Some(outcome));
}

fn finish_agent_turn(view: &mut View, key: &str, event: &Value, payload: &Value, failed: bool) {
    let role = payload["role"].as_str().unwrap_or(key);
    if is_check_role(role) {
        let mut ended = view.agents.remove(role).unwrap_or_default();
        record_finished_turn(&mut ended, event, payload, failed);
        checks::add_to_total(view, ended, failed);
    } else if !key.is_empty() {
        let agent = view.agents.entry(key.to_owned()).or_default();
        record_finished_turn(agent, event, payload, failed);
    }
}

fn record_finished_turn(agent: &mut Agent, event: &Value, payload: &Value, failed: bool) {
    agent.running = false;
    agent.parked = None;
    agent.turns += 1;
    record_usage_estimate(agent, payload);
    let ended = event["created_ms"].as_i64().filter(|ms| *ms > 0);
    if let (Some(start), Some(end)) = (agent.started_ms.take(), ended) {
        let took = end.saturating_sub(start).max(0) as u64;
        agent.busy_ms += took;
        agent.last_ms = Some(took);
    }
    agent.activity = turn_outcome(payload, failed);
}

fn record_usage_estimate(agent: &mut Agent, payload: &Value) {
    if let Some(prompt) = payload["prompt_bytes"].as_u64() {
        // About four bytes a token in English text and code.
        agent.estimated += 1;
        agent.estimated_in += prompt.div_ceil(4);
        agent.estimated_out += payload["answer_bytes"].as_u64().unwrap_or(0).div_ceil(4);
    }
}

fn turn_outcome(payload: &Value, failed: bool) -> String {
    if switched(payload) {
        "switched to another agent".into()
    } else if failed {
        format!(
            "✗ {}: {}",
            payload["status"].as_str().unwrap_or_default(),
            payload["error"].as_str().unwrap_or_default()
        )
    } else {
        "✓ turn finished".into()
    }
}
