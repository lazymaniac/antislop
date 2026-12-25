use super::*;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::launch;
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use crate::lean::native::session::fallback;
use crate::lean::store::provider_blocks::Learned;

struct PreparedAgent {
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

#[derive(Default)]
struct Refusal {
    block: Option<ProviderBlock>,
    launched: bool,
}

impl Refusal {
    fn is_missing_setup(&self, block: &ProviderBlock) -> bool {
        block.cause == BlockCause::StartFailed && !self.launched
    }
}

pub(super) fn execute(
    core: &Core,
    state: &TurnState<'_>,
    cancel: &AtomicBool,
    prompt: &impl Fn(
        crate::lean::prompt_context::SessionContext,
        &mut crate::lean::agent_tools::turn_inputs::TurnInputs,
    ) -> Result<String>,
    events: &TurnEvents<'_>,
) -> Attempt {
    let mut refusal = Refusal::default();
    let mut blocked = None;
    let mut started_ms = i64::MIN;
    let outcome = state
        .profile
        .as_ref()
        .map_err(clone_error)
        .and_then(|chain| {
            let _execution = enter_execution(core, state, cancel)?;
            started_ms = core.block_clock_ms();
            if let Some(block) = switch::block_to_pass_over(core, chain)? {
                let reason = block.reason.clone();
                blocked = Some(Blocked::Remembered(block));
                return Err(Error::Invalid(reason));
            }
            let profile = chain.primary.clone();
            let outcome =
                execute_profile(core, state, profile, cancel, prompt, events, &mut refusal);
            match refusal.block.take() {
                Some(block) if refusal.is_missing_setup(&block) => {
                    blocked = Some(Blocked::Unremembered(block));
                }
                Some(block) => {
                    let at_ms = core.block_clock_ms();
                    let signature = rounds::execution_signature(&chain.primary)?;
                    let learned = Learned {
                        signature: &signature,
                        at_ms,
                    };
                    if let Err(error) = core.store.save_provider_block(learned, &block) {
                        core.native.retire_role(state.conversation, &state.role)?;
                        return Err(Error::Invalid(format!(
                            "remembering the provider block failed: {error}; {}",
                            block.reason
                        )));
                    }
                    blocked = Some(Blocked::Now { block, at_ms });
                }
                None => {}
            }
            outcome
        });
    Attempt {
        outcome,
        blocked,
        launched: refusal.launched,
        started_ms,
    }
}

fn execute_profile(
    core: &Core,
    state: &TurnState<'_>,
    profile: ResolvedProfile,
    cancel: &AtomicBool,
    prompt: &impl Fn(
        crate::lean::prompt_context::SessionContext,
        &mut crate::lean::agent_tools::turn_inputs::TurnInputs,
    ) -> Result<String>,
    events: &TurnEvents<'_>,
    refusal: &mut Refusal,
) -> Result<agent::Outcome> {
    check_task_inputs(core, &state.role)?;
    check_retained_inputs(core, state)?;
    let (provider, binary) = (profile.provider, profile.binary.clone());
    let mut prepared = prepare_agent(core, state, profile).inspect_err(|error| {
        if state.has_fallback() {
            let setup = &launch::setup_ready;
            refusal.block = fallback::spawn_block(provider, &binary, error, setup);
        }
    })?;
    refusal.launched = true;
    prepared.native.set_fallback_available(state.has_fallback());
    announce_execution_started(state, events)?;
    let mut inputs = TurnInputs::default();
    let switched = !state.blocked.is_empty();
    let text = prompt::prepare_prompt(core, state, &prepared.spec, switched, prompt, &mut inputs)?;
    events.prompt_bytes.set(Some(text.len()));
    check_task_inputs(core, &state.role)?;
    events.announce("agent", json!({"type":"prompt", "text": text}));
    let inputs = Arc::new(std::sync::Mutex::new(inputs));
    let handler = tool_handler(core, state, inputs.clone());
    let outcome = run_cli(
        core,
        state,
        &mut prepared,
        &text,
        &handler,
        cancel,
        events,
        refusal,
    );
    *inputs.lock().expect("turn inputs mutex") = TurnInputs::default();
    outcome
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
        if spec.provider == crate::config::ProviderKind::Pi {
            // A fresh Pi path is allocated before startup can succeed. Bind
            // it only once this process is ready to receive the prompt;
            // a startup retry may still allocate another path.
            state.resume.clone()
        } else {
            native.identity().or_else(|| state.resume.clone())
        },
    )?;
    Ok(PreparedAgent {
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

#[allow(clippy::too_many_arguments)]
fn run_cli(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &mut PreparedAgent,
    text: &str,
    handler: &Arc<crate::lean::mcp::Handler>,
    cancel: &AtomicBool,
    events: &TurnEvents<'_>,
    refusal: &mut Refusal,
) -> Result<agent::Outcome> {
    prepared.native.set_tool_handler(handler.clone())?;
    prepared
        .native
        .set_protocol_observer(protocol_observer(core, state))?;
    prepared
        .native
        .set_approver(crate::lean::core::orchestration::approvals::approver(
            core,
            state.conversation,
            &state.role,
            &state.turn.id,
            &prepared.spec,
        ))?;
    let mut attempts: u32 = 0;
    loop {
        let result = prepared
            .native
            .run(&core.native, &state.turn.id, text, cancel);
        if let Err(error) = &result
            && crate::lean::ORCHESTRATION_ROLES.contains(&state.role.as_str())
        {
            if is_rejected_session(error, state.resume.as_deref()) {
                core.store
                    .retire_session(&state.turn.id, &agent::persisted_error(&error.to_string()))?;
            } else if (prepared.spec.provider != crate::config::ProviderKind::Pi
                || !prepared.native.failed_before_start())
                && let Some(identity) = prepared.native.identity()
                && state
                    .resume
                    .as_deref()
                    .is_none_or(|resume| resume == identity)
            {
                core.store.set_session(&state.turn.id, &identity)?;
            }
        }
        // A failed handoff stays pending; it is retried only on request. With
        // another profile to move to, one restart is enough.
        if state.handoff
            || !should_retry(&prepared.native, &result, cancel)
            || state.has_fallback() && attempts > 0
        {
            if state.has_fallback()
                && let Err(error) = &result
            {
                refusal.block = prepared
                    .native
                    .take_block()
                    .or_else(|| prepared.native.start_failure(error, cancel));
            }
            // The result is recorded, so the CLI would only keep generating
            // a closing message. Workers and reviewers start each round on a
            // fresh conversation, so end the process now; the provider
            // session stays recorded for a same-round resume.
            if result.is_ok() && !crate::lean::ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
                core.native.retire_role(state.conversation, &state.role)?;
            }
            return result;
        }
        attempts = attempts.saturating_add(1);
        announce_startup_retry(events, attempts);
        for _ in 0..(30 * u64::from(attempts).min(10)) {
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        restart_native(core, state, prepared, handler).inspect_err(|error| {
            if state.has_fallback() && !cancel.load(Ordering::SeqCst) {
                let spec = &prepared.spec;
                refusal.block = Some(fallback::restart_block(spec.provider, &spec.binary, error));
            }
        })?;
    }
}

fn is_rejected_session(error: &Error, resumed: Option<&str>) -> bool {
    if resumed.is_none() {
        return false;
    }
    let diagnostic = error.to_string().to_ascii_lowercase();
    (diagnostic.contains("session ") && diagnostic.contains(" was not found"))
        || [
            "session not found",
            "thread not found",
            "unknown session",
            "invalid session id",
            "session has expired",
            "cannot resume session",
            "unable to resume thread",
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

fn restart_native(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &mut PreparedAgent,
    handler: &Arc<crate::lean::mcp::Handler>,
) -> Result<()> {
    prepared.native = core.native.prepare_scoped(
        core,
        state.conversation,
        &state.role,
        &prepared.spec,
        &prepared.scope,
    )?;
    prepared.native.set_fallback_available(state.has_fallback());
    prepared.native.set_tool_handler(handler.clone())?;
    prepared
        .native
        .set_protocol_observer(protocol_observer(core, state))?;
    prepared
        .native
        .set_approver(crate::lean::core::orchestration::approvals::approver(
            core,
            state.conversation,
            &state.role,
            &state.turn.id,
            &prepared.spec,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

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
