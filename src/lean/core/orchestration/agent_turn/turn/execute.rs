use super::*;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::prompt_context::SessionContext;
use std::{thread, time::Duration};

#[path = "park.rs"]
mod park;
#[path = "recover.rs"]
mod recover;

struct PreparedAgent {
    signature: String,
    spec: agent::Spec,
    scope: String,
    native: Arc<native::Session>,
}

pub(super) fn execute(
    core: &Core,
    mut state: TurnState<'_>,
    cancel: &AtomicBool,
    mut prompt: impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
    events: &TurnEvents<'_>,
    caller: TurnCaller,
) -> Result<agent::Outcome> {
    let profile = state.profile.as_ref().map_err(clone_error)?.clone();
    let _execution = enter_execution(core, &state, cancel)?;
    let mut prepared = launch_agent(core, &state, profile, events)?;
    loop {
        let mut inputs = TurnInputs::default();
        let text = prompt::prepare_prompt(core, &state, &prepared.spec, &mut prompt, &mut inputs)
            .map_err(|error| discard_unprompted_fresh_session(core, &state, error))?;
        announce_prompt(core, &state.role, &text, events)?;
        let inputs = Arc::new(Mutex::new(inputs));
        let handler = tool_handler(core, &state, inputs.clone());
        let turn = park::ParkedRun {
            core,
            state: &state,
            inputs: &inputs,
            handler: &handler,
            cancel,
            events,
            prompt: &text,
            caller,
        };
        let outcome = run_cli(&turn, &mut prepared);
        *inputs.lock().expect("turn inputs mutex") = TurnInputs::default();
        // A parked turn keeps its session, and a failed handoff waits for the
        // user's request.
        let replaceable = !state.handoff && events.park_claim.borrow().is_none();
        let resumed = state.resume.as_deref().filter(|_| replaceable);
        let used_tools = prepared.native.used_tools();
        let Some(reason) = rejected_resume(resumed, used_tools, &outcome, cancel) else {
            return outcome;
        };
        recover_fresh(core, &mut state, &mut prepared, reason, events)?;
    }
}

fn launch_agent(
    core: &Core,
    state: &TurnState<'_>,
    profile: ResolvedProfile,
    events: &TurnEvents<'_>,
) -> Result<PreparedAgent> {
    check_task_inputs(core, &state.role)?;
    check_retained_inputs(core, state)?;
    if let Some(rounds::ResumeDecision::Fresh { reason }) = &state.decision {
        announce_fresh_session(events, &state.role, reason);
        core.native.retire_role(state.conversation, &state.role)?;
    }
    let prepared = prepare_agent(core, state, profile)?;
    announce_execution_started(state, events)?;
    Ok(prepared)
}

fn announce_prompt(core: &Core, role: &str, text: &str, events: &TurnEvents<'_>) -> Result<()> {
    events.prompt_bytes.set(Some(text.len()));
    check_task_inputs(core, role)?;
    events.announce("agent", json!({"type":"prompt", "text": text}));
    Ok(())
}

fn discard_unprompted_fresh_session(core: &Core, state: &TurnState<'_>, error: Error) -> Error {
    if state.resume.is_some() {
        return error;
    }
    let discarded = core
        .store
        .unbind_session(&state.turn.id)
        .and_then(|()| core.native.retire_role(state.conversation, &state.role));
    match discarded {
        Ok(()) => error,
        Err(cause) => Error::Invalid(format!(
            "{error}; discarding the unused session also failed: {cause}"
        )),
    }
}

/// The diagnostic of a resume the provider refused, so the session is retired
/// and the turn runs again without it. A tool call shows that the resumed
/// session was running, so later text is not a refusal. Known limit:
/// `used_tools` counts only calls to antislop's gateway tools, not the CLI's
/// own shell or file tools, so text shown before the first gateway call can
/// still match.
fn rejected_resume(
    resumed: Option<&str>,
    used_tools: bool,
    outcome: &Result<agent::Outcome>,
    cancel: &AtomicBool,
) -> Option<String> {
    let error = outcome.as_ref().err()?;
    (is_rejected_session(error, resumed) && !used_tools && !cancel.load(Ordering::SeqCst))
        .then(|| agent::persisted_error(&error.to_string()))
}

fn recover_fresh(
    core: &Core,
    state: &mut TurnState<'_>,
    prepared: &mut PreparedAgent,
    reason: String,
    events: &TurnEvents<'_>,
) -> Result<()> {
    announce_fresh_session(events, &state.role, &reason);
    core.native.retire_role(state.conversation, &state.role)?;
    core.store.unbind_session(&state.turn.id)?;
    core.store.withdraw_refused_prompt(&state.turn.id)?;
    state.resume = None;
    state.decision = Some(rounds::ResumeDecision::fresh(reason));
    prepared.spec.resume = None;
    prepared.native = core.native.prepare_scoped(
        core,
        state.conversation,
        &state.role,
        &prepared.spec,
        &prepared.scope,
    )?;
    Ok(())
}

fn announce_fresh_session(events: &TurnEvents<'_>, role: &str, reason: &str) {
    let reason = agent::persisted_error(reason);
    events.announce(
        "notice",
        json!({"text":format!("Starting a new {role} session with the retained context: {reason}")}),
    );
}

fn enter_execution(
    core: &Core,
    state: &TurnState<'_>,
    cancel: &AtomicBool,
) -> Result<crate::lean::core::execution::Lease> {
    loop {
        setup::wait_until_resumed(core, state.conversation, &state.role, cancel)?;
        let lease =
            core.execution
                .enter(&state.turn.id, state.conversation, &state.role, cancel)?;
        if ORCHESTRATION_ROLES.contains(&state.role.as_str())
            || state.role == PLAN_REVIEWER
            || !core.store.paused(state.conversation)?
        {
            return Ok(lease);
        }
        // The conversation was paused while this turn queued. Do not reserve
        // the only execution slot while waiting for the user to resume it.
        drop(lease);
    }
}

fn clone_error(error: &Error) -> Error {
    Error::Invalid(error.to_string())
}

fn prepare_agent(
    core: &Core,
    state: &TurnState<'_>,
    profile: ResolvedProfile,
) -> Result<PreparedAgent> {
    let (profile_name, effort, spec) = agent_spec(core, state, profile);
    if let Some((id, _reviewer)) = task_role(&state.role) {
        let task = core
            .store
            .task_by_id(id)?
            .ok_or_else(|| Error::Invalid("task no longer exists".into()))?;
        let contract: TaskContract = serde_json::from_value(task.spec.clone())?;
        contract.require_not_deferred()?;
    }
    let scope = session_scope(core, state, &profile_name, effort, &spec)?;
    if state.replace_session {
        core.native.retire_role(state.conversation, &state.role)?;
    }
    let native =
        core.native
            .prepare_scoped(core, state.conversation, &state.role, &spec, &scope)?;
    record_run_context(
        core,
        state,
        &spec,
        &profile_name,
        native.verified_identity().or_else(|| state.resume.clone()),
    )?;
    let signature = rounds::spec_signature(&profile_name, effort, &spec)?;
    Ok(PreparedAgent {
        signature,
        spec,
        scope,
        native,
    })
}

fn agent_spec(
    core: &Core,
    state: &TurnState<'_>,
    profile: ResolvedProfile,
) -> (String, crate::config::Effort, agent::Spec) {
    let name = profile.profile.clone();
    let effort = profile.effort;
    let spec = agent::Spec {
        provider: profile.provider,
        binary: profile.binary,
        args: profile.args,
        model: profile.model,
        effort: profile.native_effort,
        cwd: state.cwd.clone(),
        runtime: core.state.clone(),
        add_dirs: state.add_dirs.clone(),

        resume: state.resume.clone(),
    };
    (name, effort, spec)
}

fn session_scope(
    core: &Core,
    state: &TurnState<'_>,
    profile: &str,
    effort: crate::config::Effort,
    spec: &agent::Spec,
) -> Result<String> {
    match &state.session_policy {
        SessionPolicy::Role => Ok(crate::lean::native::role_phase_scope(
            core,
            state.conversation,
            &state.role,
        )),
        SessionPolicy::Independent => Ok(format!("turn:{}", state.turn.id)),
        policy @ SessionPolicy::TaskRound { .. } => Ok(format!(
            "{policy:?}:{profile}:{}",
            rounds::spec_signature(profile, effort, spec)?
        )),
    }
}

fn record_run_context(
    core: &Core,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    profile: &str,
    identity: Option<String>,
) -> Result<()> {
    core.store
        .record_run_context(&run_context(state, spec, profile, identity.clone()))?;
    if let Some(identity) = identity {
        core.store.set_session(&state.turn.id, &identity)?;
    }
    Ok(())
}

fn run_context(
    state: &TurnState<'_>,
    spec: &agent::Spec,
    profile: &str,
    identity: Option<String>,
) -> store::RunContext {
    store::RunContext {
        turn_id: state.turn.id.clone(),
        conversation: state.conversation.into(),
        role: state.role.clone(),
        provider: state.provider.clone(),
        profile: profile.into(),
        cwd: spec.cwd.clone(),
        add_dirs: spec.add_dirs.clone(),

        provider_thread_id: (spec.provider == crate::config::ProviderKind::Codex)
            .then(|| identity.clone())
            .flatten(),
        provider_session_id: (spec.provider != crate::config::ProviderKind::Codex)
            .then(|| identity.clone())
            .flatten(),
    }
}

#[path = "prompt.rs"]
mod prompt;

fn check_task_inputs(core: &Core, role: &str) -> Result<()> {
    let Some((id, _)) = task_role(role) else {
        return Ok(());
    };
    if let Some(task) = core.store.task_by_id(id)? {
        require(
            task.status != status::STALE,
            "task was invalidated before its process started",
        )?;
        core.store.assert_task_inputs(&task)?;
    }
    Ok(())
}

fn check_retained_inputs(core: &Core, state: &TurnState<'_>) -> Result<()> {
    let Some((id, reviewer)) = task_role(&state.role) else {
        return Ok(());
    };
    let task = core
        .store
        .task_by_id(id)?
        .ok_or_else(|| Error::Invalid("task no longer exists".into()))?;
    let contract: TaskContract = serde_json::from_value(task.spec)?;
    if reviewer {
        // The turn must be an exactly-registered marked review turn
        // whose generation pin is present and intact; a missing or
        // corrupt pin errors before the native CLI connects, never
        // falls back to defaults or live configuration.
        // Errors on a missing/corrupt pin, a scope or generation
        // mismatch, or a marked generation whose pin is gone.
        let _binding = core.store.review_risk_binding_for_turn(&state.turn.id)?;
        core.check_planning_task_inputs(
            state.conversation,
            &state.role,
            &state.turn.id,
            &contract,
        )?;
    }
    for input in &contract.result_inputs {
        let result = core
            .store
            .historical_result(state.conversation, &input.result_ref)
            .and_then(|reference| core.store.referenced_worker_report(&reference));
        result.map_err(|error| {
            Error::Invalid(format!(
                "task {}: required input {}: {error}",
                contract.id, input.alias
            ))
        })?;
    }
    Ok(())
}

fn tool_handler(
    core: &Core,
    state: &TurnState<'_>,
    inputs: Arc<std::sync::Mutex<TurnInputs>>,
) -> Arc<crate::lean::mcp::Handler> {
    let weak = core.weak.get().expect("core weak reference").clone();
    let (conversation, role, turn) = (
        state.conversation.to_owned(),
        state.role.clone(),
        state.turn.id.clone(),
    );
    Arc::new(move |tool, args| {
        let core = weak
            .upgrade()
            .ok_or_else(|| Error::Invalid("daemon stopped".into()))?;
        let suspension = (!core.config_snapshot().policy.single_agent && coordination_tool(tool))
            .then(|| core.execution.suspend(&turn))
            .flatten();
        let outcome = (|| {
            if tool == "read_turn_input" {
                core.require_open_agent_turn(&conversation, &role, &turn)?;
                return inputs.lock().expect("turn inputs mutex").read(&turn, args);
            }
            let input_gate = if tool == "revise_plan" && !args["scope"].is_null() {
                "revise_plan scope changes"
            } else {
                tool
            };
            inputs
                .lock()
                .expect("turn inputs mutex")
                .require_reads(input_gate)?;
            core.agent_tool(&conversation, &role, &turn, tool, args)
        })();
        if let Some(suspension) = suspension {
            suspension.resume(|| false)?;
        }
        record_rejected_tool(&core, &conversation, &turn, tool, &outcome)?;
        outcome
    })
}

// Only coordination can need another agent before this turn finishes. Ordinary
// file/evidence tools retain the slot to avoid needless local-model context swaps.
fn coordination_tool(tool: &str) -> bool {
    matches!(
        tool,
        "ask"
            | "consult_planning"
            | "read_planning_result"
            | "revise_plan"
            | "request_replan"
            | "resume_task"
            | "retry_task"
            | "answer_agent"
            | "decide_approval"
            | "defer_to_user"
            | "wait_for_answer"
    )
}

fn protocol_observer(
    core: &Core,
    state: &TurnState<'_>,
) -> Arc<crate::lean::mcp::ProtocolObserver> {
    let weak = core.weak.get().expect("core weak reference").clone();
    let conversation = state.conversation.to_owned();
    let turn = state.turn.id.clone();
    Arc::new(move |event| {
        let core = weak
            .upgrade()
            .ok_or_else(|| Error::Invalid("daemon stopped".into()))?;
        core.store
            .append_event(
                &conversation,
                Some(&turn),
                None,
                "agent_tool_rejected",
                event,
            )
            .map(|_| ())
    })
}

fn record_rejected_tool(
    core: &Core,
    conversation: &str,
    turn: &str,
    tool: &str,
    outcome: &Result<serde_json::Value>,
) -> Result<()> {
    let Err(error) = outcome else {
        return Ok(());
    };
    core.store
        .append_event(
            conversation,
            Some(turn),
            None,
            "agent_tool_rejected",
            &json!({
                "tool":agent::persisted_error(tool),
                "error":agent::persisted_error(&error.to_string())
            }),
        )
        .map_err(|logging| {
            Error::Invalid(format!(
                "{error}; recording tool rejection also failed: {logging}"
            ))
        })?;
    Ok(())
}

fn run_cli(turn: &park::ParkedRun<'_>, prepared: &mut PreparedAgent) -> Result<agent::Outcome> {
    turn.core
        .store
        .prepare_submission(&turn.state.turn.id, turn.prompt)?;
    turn.attach(prepared)?;
    drive(turn, prepared, park::Send::original(turn.prompt))
}

/// Types `send` into the attached session and sees the turn through to its
/// result, parking and waking as often as the provider requires.
fn drive(
    turn: &park::ParkedRun<'_>,
    prepared: &mut PreparedAgent,
    mut send: park::Send,
) -> Result<agent::Outcome> {
    let park::ParkedRun {
        core,
        state,
        cancel,
        events,
        ..
    } = *turn;
    let mut attempts: u32 = 0;
    loop {
        if let Some(pid) = prepared.native.pid() {
            core.store.set_turn_pid(&state.turn.id, pid)?;
        }
        prepared
            .native
            .set_next_submission(send.origin, send.attempt)?;
        // A woken turn, including one whose relaunch failed at startup and
        // was retried, honours a pause right up to typing.
        prepared
            .native
            .set_hold_on_pause(events.park_claim.borrow().is_some());
        let result = match prepared
            .native
            .run(&core.native, &state.turn.id, &send.text, cancel)
        {
            Ok(agent::RunOutcome::Completed(outcome)) => Ok(outcome),
            Ok(agent::RunOutcome::Parked(block)) => match turn.park_and_wake(prepared, &block) {
                Ok(next) => {
                    send = next;
                    attempts = 0;
                    continue;
                }
                Err(error) => {
                    // Nothing wakes this session any more.
                    core.native.retire_role(state.conversation, &state.role)?;
                    return Err(error);
                }
            },
            Err(error) => Err(error),
        };
        let parked_before = events.park_claim.borrow().is_some();
        let retired = record_session(turn, prepared, &result, parked_before)?;
        // A failed handoff stays pending; it is retried only on request.
        if retired || state.handoff || !should_retry(&prepared.native, &result, cancel) {
            // The result is recorded, so the CLI would only keep generating
            // a closing message. End the process now; the provider session
            // stays recorded, and the role's next turn resumes it.
            if result.is_ok() && !crate::lean::ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
                core.native.retire_role(state.conversation, &state.role)?;
            }
            return result;
        }
        attempts = attempts.saturating_add(1);
        announce_startup_retry(events, attempts);
        if !wait_before_retry(attempts, cancel) {
            return result;
        }
        restart_native(turn, prepared)?;
    }
}

/// Returns whether it retired a refused session. A turn that parked keeps its
/// session: it cannot take another.
fn record_session(
    turn: &park::ParkedRun<'_>,
    prepared: &PreparedAgent,
    result: &Result<agent::Outcome>,
    parked_before: bool,
) -> Result<bool> {
    let (store, id) = (&turn.core.store, &turn.state.turn.id);
    let resumed = turn.state.resume.as_deref();
    let used_tools = prepared.native.used_tools();
    if !parked_before
        && let Some(reason) = rejected_resume(resumed, used_tools, result, turn.cancel)
    {
        store.retire_session(id, &reason)?;
        return Ok(true);
    }
    if result.is_err()
        && let Some(identity) = prepared.native.verified_identity()
        && resumed.is_none_or(|resume| resume == identity)
    {
        store.set_session(id, &identity)?;
    }
    Ok(false)
}

/// Returns `false` when the turn was cancelled while waiting.
fn wait_before_retry(attempts: u32, cancel: &AtomicBool) -> bool {
    for _ in 0..(30 * u64::from(attempts).min(10)) {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

fn is_rejected_session(error: &Error, resumed: Option<&str>) -> bool {
    if resumed.is_none() {
        return false;
    }
    let diagnostic = error.to_string().to_ascii_lowercase();
    if [
        "[login_required]",
        "[provider_limit]",
        "[unexpected_dialog]",
        "[cancelled]",
    ]
    .iter()
    .any(|marker| diagnostic.contains(marker))
    {
        return false;
    }
    (diagnostic.contains("session ") && diagnostic.contains(" was not found"))
        || [
            "session not found",
            "thread not found",
            "unknown session",
            "invalid session id",
            "session has expired",
            "cannot resume session",
            "unable to resume thread",
            "no conversation found",
            "no saved session found",
            "invalid session identifier",
        ]
        .iter()
        .any(|marker| diagnostic.contains(marker))
}

fn should_retry(
    native: &native::Session,
    result: &Result<agent::Outcome>,
    cancel: &AtomicBool,
) -> bool {
    result.as_ref().is_err_and(|error| {
        !tasks::needs_user_action(&error.to_string())
            && ![
                "[unexpected_dialog]",
                crate::lean::launch::providers::pi::CONFIGURATION_ERROR,
                "unknown option",
                "unknown flag",
                "unrecognized option",
                "unexpected argument",
                "unrecognized arguments",
            ]
            .iter()
            .any(|marker| error.to_string().to_ascii_lowercase().contains(marker))
    }) && native.failed_before_start()
        && !cancel.load(Ordering::SeqCst)
}

fn announce_startup_retry(events: &TurnEvents<'_>, attempts: u32) {
    events.announce("planning_progress", json!({"text":format!("The agent CLI failed while starting; starting it again (attempt {attempts})")}));
}

fn restart_native(turn: &park::ParkedRun<'_>, prepared: &mut PreparedAgent) -> Result<()> {
    prepared.native = turn.core.native.prepare_scoped(
        turn.core,
        turn.state.conversation,
        &turn.state.role,
        &prepared.spec,
        &prepared.scope,
    )?;
    turn.attach(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn only_a_refused_resume_replaces_the_session() {
        let rejected =
            |text: &str, resumed| is_rejected_session(&Error::Invalid(text.into()), resumed);
        for refusal in [
            "Session T1 was not found",
            "No conversation found with session ID: T1",
            "No saved session found with ID T1",
            "Invalid session identifier \"T1\"",
        ] {
            assert!(rejected(refusal, Some("T1")), "{refusal}");
            assert!(!rejected(refusal, None), "{refusal}");
        }
        for marker in [
            "[login_required]",
            "[provider_limit]",
            "[unexpected_dialog]",
            "[cancelled]",
        ] {
            let text = format!("{marker} session not found");
            assert!(!rejected(&text, Some("T1")), "{text}");
        }
        assert!(!rejected("the CLI exited with status 1", Some("T1")));
    }

    #[test]
    fn a_refused_resume_is_not_rerun_after_tool_use_or_cancellation() {
        let refused = Err(Error::Invalid("Session T1 was not found".into()));
        let rerun = |used_tools, cancelled| {
            let cancel = AtomicBool::new(cancelled);
            rejected_resume(Some("T1"), used_tools, &refused, &cancel).is_some()
        };
        assert!(rerun(false, false));
        assert!(!rerun(false, true));
        assert!(!rerun(true, false));
    }

    #[test]
    fn rejected_dependency_tool_redacts_persisted_diagnostic_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("state");
        let config =
            Config::from_toml(include_str!("../../../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config.clone()).unwrap();
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        let tasks = core
            .store
            .add_plan(
                &conversation,
                &[
                    json!({"id":"inventory","title":"Inventory","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"List inputs","change_kind":"none","kind":"analysis"}),
                    json!({"id":"consumer","title":"Consumer","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Use inventory","change_kind":"none","kind":"analysis","depends_on":["inventory"]}),
                ],
            )
            .unwrap();
        let mut inventory = tasks
            .iter()
            .find(|task| task.spec["id"] == "inventory")
            .unwrap()
            .clone();
        inventory.status = crate::lean::tasks::status::APPROVED.into();
        inventory.report = Some("Inventory findings".into());
        core.store.update_task(&inventory).unwrap();
        core.store
            .test_completion(&inventory, inventory.report.as_deref().unwrap());
        let consumer = tasks
            .iter()
            .find(|task| task.spec["id"] == "consumer")
            .unwrap();
        let role = format!("worker:{}", consumer.id);
        let turn = core
            .store
            .start_turn(&conversation, &role, "fixture", 0, Some(&consumer.plan_id))
            .unwrap();

        let outcome = core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "read_dependency_result",
            &json!({"dependency":"missing token=dependency-secret"}),
        );
        let error = outcome.as_ref().unwrap_err().to_string();
        assert!(error.contains("inventory"), "{error}");
        assert!(error.contains(&consumer.id), "{error}");
        assert!(error.contains("dependency-secret"), "{error}");
        record_rejected_tool(
            &core,
            &conversation,
            &turn.id,
            "read_dependency_result",
            &outcome,
        )
        .unwrap();

        let unknown_tool = "unknown token=tool-secret";
        let unknown_outcome =
            core.agent_tool(&conversation, &role, &turn.id, unknown_tool, &json!({}));
        record_rejected_tool(
            &core,
            &conversation,
            &turn.id,
            unknown_tool,
            &unknown_outcome,
        )
        .unwrap();

        drop(core);
        let reopened = Core::open(&state, config).unwrap();
        let events = reopened.store.events_since(&conversation, 0, 100).unwrap();
        let rejections = events
            .iter()
            .filter(|event| event.kind == "agent_tool_rejected")
            .collect::<Vec<_>>();
        assert_eq!(rejections.len(), 2);
        let rejection = rejections[0];
        assert_eq!(rejection.turn_id.as_deref(), Some(turn.id.as_str()));
        assert_eq!(rejection.payload["tool"], "read_dependency_result");
        assert_eq!(rejection.payload["error"], agent::persisted_error(&error));
        assert!(!rejection.payload.to_string().contains("dependency-secret"));
        assert_eq!(rejections[1].payload["tool"], "unknown [REDACTED]");
        assert!(!rejections[1].payload.to_string().contains("tool-secret"));

        let mut replayed_view = crate::lean::tui::view::View::default();
        for event in &events {
            replayed_view.apply(&serde_json::to_value(event).unwrap());
        }
        assert!(replayed_view.cards.iter().all(|card| !matches!(card,
            crate::lean::tui::view::TranscriptCard::System { title, text, .. }
                if title == "Agent tool rejected" || text.contains("dependency-secret")
        )));
        assert!(
            replayed_view
                .transcript
                .iter()
                .all(|entry| !entry.text.contains("dependency-secret"))
        );
    }
}
