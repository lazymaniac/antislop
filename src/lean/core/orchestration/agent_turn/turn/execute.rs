use super::*;
use crate::config::ProviderKind;
use crate::invalid;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::code_review::is_review_agent;
use crate::lean::core::held::is_held_by_pause;
use crate::lean::launch;
use crate::lean::mcp::{Handler, ProtocolObserver};
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use crate::lean::native::session::fallback;
use crate::lean::prompt_context::SessionContext;
use crate::lean::store::provider_blocks::Learned;

#[path = "park.rs"]
mod park;
#[path = "recover.rs"]
mod recover;
#[path = "run.rs"]
mod run;
use run::{FailedRun, is_rejected_session, run_profile};

struct PreparedAgent {
    signature: String,
    spec: agent::Spec,
    scope: String,
    native: Arc<native::Session>,
}

/// How one profile's run of the turn ended.
pub(super) struct Attempt {
    pub(super) outcome: Result<agent::Outcome>,
    pub(super) blocked: Option<Blocked>,
    /// Whether a CLI was started.
    pub(super) launched: bool,
    pub(super) started_ms: i64,
}

pub(super) enum Blocked {
    Now {
        block: ProviderBlock,
        at_ms: i64,
    },
    /// Found by a local check that started no CLI; every turn repeats it.
    Unremembered(ProviderBlock),
    Remembered(ProviderBlock),
}

pub(super) struct AttemptContext<'a> {
    pub(super) core: &'a Core,
    pub(super) cancel: &'a AtomicBool,
    pub(super) events: &'a TurnEvents<'a>,
    pub(super) caller: TurnCaller,
}

pub(super) fn execute(
    context: &AttemptContext<'_>,
    state: &mut TurnState<'_>,
    prompt: &mut impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
) -> Attempt {
    attempt(context, state, prompt).unwrap_or_else(|error| Attempt {
        outcome: Err(error),
        blocked: None,
        launched: false,
        started_ms: i64::MIN,
    })
}

fn attempt(
    context: &AttemptContext<'_>,
    state: &mut TurnState<'_>,
    prompt: &mut impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
) -> Result<Attempt> {
    let core = context.core;
    let chain = state.profile.as_ref().map_err(clone_error)?.clone();
    let _execution = enter_execution(core, state, context.cancel)?;
    let started_ms = core.block_clock_ms();
    if let Some(block) = switch::block_to_pass_over(core, &chain)? {
        return Ok(Attempt {
            outcome: Err(invalid(&block.reason)),
            blocked: Some(Blocked::Remembered(block)),
            launched: false,
            started_ms,
        });
    }
    let prepared = start_profile(core, state, chain.primary.clone());
    let launched = prepared.is_ok();
    let mut ended = prepared.and_then(|prepared| run_profile(context, state, prepared, prompt));
    let block = ended.as_mut().err().and_then(|failed| failed.block.take());
    let blocked = block.map(|block| note_block(core, state, &chain.primary, block, launched));
    let mut outcome = ended.map_err(|failed| failed.error);
    // No later turn of a review agent uses its CLI. Ending it while this turn
    // holds its slot keeps one-agent mode to one CLI.
    if is_review_agent(&state.role) {
        let retired = core.native.retire_role(state.conversation, &state.role);
        outcome = with_retirement(outcome, retired);
    }
    Ok(Attempt {
        outcome,
        blocked: blocked.transpose()?,
        launched,
        started_ms,
    })
}

/// A CLI that cannot be ended must not hide why its turn failed.
fn with_retirement(outcome: Result<agent::Outcome>, retired: Result<()>) -> Result<agent::Outcome> {
    match (outcome, retired) {
        (Err(failed), Err(retire)) => Err(invalid(format!("{failed}; {retire}"))),
        (outcome, retired) => retired.and(outcome),
    }
}

fn note_block(
    core: &Core,
    state: &TurnState<'_>,
    profile: &ResolvedProfile,
    block: ProviderBlock,
    launched: bool,
) -> Result<Blocked> {
    let missing_setup = block.cause == BlockCause::StartFailed && !launched;
    if missing_setup {
        return Ok(Blocked::Unremembered(block));
    }
    let at_ms = core.block_clock_ms();
    let signature = rounds::execution_signature(profile)?;
    let learned = Learned {
        signature: &signature,
        at_ms,
    };
    if let Err(error) = core.store.save_provider_block(learned, &block) {
        core.native.retire_role(state.conversation, &state.role)?;
        return Err(invalid(format!(
            "remembering the provider block failed: {error}; {}",
            block.reason
        )));
    }
    Ok(Blocked::Now { block, at_ms })
}

fn start_profile(
    core: &Core,
    state: &TurnState<'_>,
    profile: ResolvedProfile,
) -> std::result::Result<PreparedAgent, FailedRun> {
    check_task_inputs(core, &state.role)?;
    check_retained_inputs(core, state)?;
    let (provider, binary) = (profile.provider, profile.binary.clone());
    prepare_agent(core, state, profile).map_err(|error| {
        let block = state
            .has_fallback()
            .then(|| fallback::spawn_block(provider, &binary, &error, &launch::setup_ready));
        FailedRun {
            block: block.flatten(),
            ..error.into()
        }
    })
}

/// Ends a new session whose prompt could not be prepared, so that no later turn
/// resumes it.
fn discard_unprompted_fresh_session(core: &Core, state: &TurnState<'_>, error: Error) -> Error {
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
    error: &Error,
    cancel: &AtomicBool,
) -> Option<String> {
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
        if !is_held_by_pause(&state.role) || !core.store.paused(state.conversation)? {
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
    require_startable(core, state, &spec, &scope)?;
    if state.replaces_cli() {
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

/// Preparing a session ends the role's other CLI, which a later profile may
/// continue, so a profile that cannot start must fail first.
fn require_startable(
    core: &Core,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    scope: &str,
) -> Result<()> {
    if !state.has_fallback() {
        return Ok(());
    }
    let reused = match core.native.get(state.conversation, &state.role)? {
        Some(live) if !state.replaces_cli() => live.serves(core, &state.role, spec, scope)?,
        _ => false,
    };
    if reused {
        return Ok(());
    }
    fallback::require_startable(spec.provider, &spec.binary)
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
        SessionPolicy::Role => Ok(native::role_session_scope(
            core,
            state.conversation,
            &state.role,
            profile,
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

        provider_thread_id: (spec.provider == ProviderKind::Codex)
            .then(|| identity.clone())
            .flatten(),
        provider_session_id: (spec.provider != ProviderKind::Codex)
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

fn protocol_observer(core: &Core, state: &TurnState<'_>) -> Arc<ProtocolObserver> {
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

fn tool_handler(
    core: &Core,
    state: &TurnState<'_>,
    inputs: Arc<Mutex<TurnInputs>>,
) -> Arc<Handler> {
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
        let refused = Error::Invalid("Session T1 was not found".into());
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
