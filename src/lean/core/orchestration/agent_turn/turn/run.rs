//! Running a prepared agent's CLI, and starting it again when it fails before it
//! took the prompt.

use super::super::*;
use super::PreparedAgent;
use crate::config::ProviderKind;
use crate::lean::core::orchestration::approvals::approver;
use crate::lean::launch;
use crate::lean::mcp::{Handler, ProtocolObserver};
use crate::lean::native::blocks::ProviderBlock;
use crate::lean::native::session::fallback;
use std::thread;
use std::time::Duration;

/// A failed CLI run, with the provider's block when that is what failed it.
pub(super) struct FailedRun {
    pub(super) error: Error,
    pub(super) block: Option<ProviderBlock>,
}

impl From<Error> for FailedRun {
    fn from(error: Error) -> Self {
        Self { error, block: None }
    }
}

pub(super) fn run_cli(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &mut PreparedAgent,
    text: &str,
    handler: &Arc<Handler>,
    cancel: &AtomicBool,
    events: &TurnEvents<'_>,
) -> std::result::Result<agent::Outcome, FailedRun> {
    connect_native(core, state, prepared, handler)?;
    let mut attempts: u32 = 0;
    loop {
        let result = prepared
            .native
            .run(&core.native, &state.turn.id, text, cancel);
        if let Err(error) = &result {
            record_session_of_failure(core, state, prepared, error)?;
        }
        if !should_retry(state, &prepared.native, &result, attempts, cancel) {
            return finish_run(core, state, &prepared.native, result, cancel);
        }
        attempts = attempts.saturating_add(1);
        announce_startup_retry(events, attempts);
        if !wait_to_restart(attempts, cancel) {
            return result.map_err(FailedRun::from);
        }
        restart_native(core, state, prepared, handler, cancel)?;
    }
}

fn finish_run(
    core: &Core,
    state: &TurnState<'_>,
    native: &native::Session,
    result: Result<agent::Outcome>,
    cancel: &AtomicBool,
) -> std::result::Result<agent::Outcome, FailedRun> {
    // The result is recorded, so the CLI would only keep generating
    // a closing message. Workers and reviewers start each round on a
    // fresh conversation, so end the process now; the provider
    // session stays recorded for a same-round resume.
    if result.is_ok() && !ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
        core.native.retire_role(state.conversation, &state.role)?;
    }
    result.map_err(|error| FailedRun {
        block: block_of_failure(state, native, &error, cancel),
        error,
    })
}

fn wait_to_restart(attempts: u32, cancel: &AtomicBool) -> bool {
    for _ in 0..(30 * u64::from(attempts).min(10)) {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

fn record_session_of_failure(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &PreparedAgent,
    error: &Error,
) -> Result<()> {
    if !ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
        return Ok(());
    }
    if is_rejected_session(error, state.resume.as_deref()) {
        let reason = agent::persisted_error(&error.to_string());
        return core.store.retire_session(&state.turn.id, &reason);
    }
    if (prepared.spec.provider != ProviderKind::Pi || !prepared.native.failed_before_start())
        && let Some(identity) = prepared.native.identity()
        && state
            .resume
            .as_deref()
            .is_none_or(|resume| resume == identity)
    {
        core.store.set_session(&state.turn.id, &identity)?;
    }
    Ok(())
}

fn block_of_failure(
    state: &TurnState<'_>,
    native: &native::Session,
    error: &Error,
    cancel: &AtomicBool,
) -> Option<ProviderBlock> {
    if !state.has_fallback() {
        return None;
    }
    native
        .take_block()
        .or_else(|| native.start_failure(error, cancel))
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

/// A failed handoff stays pending; it is retried only on request. With another
/// profile to move to, one restart is enough.
fn should_retry(
    state: &TurnState<'_>,
    native: &native::Session,
    result: &Result<agent::Outcome>,
    attempts: u32,
    cancel: &AtomicBool,
) -> bool {
    let may_restart = !state.handoff && (attempts == 0 || !state.has_fallback());
    may_restart
        && result.as_ref().is_err_and(|error| {
            !tasks::needs_user_action(&error.to_string())
                && ![
                    "[unexpected_dialog]",
                    launch::providers::pi::CONFIGURATION_ERROR,
                    "unknown option",
                    "unknown flag",
                    "unrecognized option",
                    "unexpected argument",
                    "unrecognized arguments",
                ]
                .iter()
                .any(|marker| error.to_string().to_ascii_lowercase().contains(marker))
        })
        && native.failed_before_start()
        && !cancel.load(Ordering::SeqCst)
}

fn announce_startup_retry(events: &TurnEvents<'_>, attempts: u32) {
    events.announce("planning_progress", json!({"text":format!("The agent CLI failed while starting; starting it again (attempt {attempts})")}));
}

fn restart_native(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &mut PreparedAgent,
    handler: &Arc<Handler>,
    cancel: &AtomicBool,
) -> std::result::Result<(), FailedRun> {
    let restarted = core
        .native
        .prepare_scoped(
            core,
            state.conversation,
            &state.role,
            &prepared.spec,
            &prepared.scope,
        )
        .and_then(|native| {
            prepared.native = native;
            connect_native(core, state, prepared, handler)
        });
    restarted.map_err(|error| {
        let spec = &prepared.spec;
        let switches = state.has_fallback() && !cancel.load(Ordering::SeqCst);
        let block = switches.then(|| fallback::restart_block(spec.provider, &spec.binary, &error));
        FailedRun { error, block }
    })
}

fn connect_native(
    core: &Core,
    state: &TurnState<'_>,
    prepared: &PreparedAgent,
    handler: &Arc<Handler>,
) -> Result<()> {
    prepared.native.set_fallback_available(state.has_fallback());
    prepared.native.set_tool_handler(handler.clone())?;
    prepared
        .native
        .set_protocol_observer(protocol_observer(core, state))?;
    prepared.native.set_approver(approver(
        core,
        state.conversation,
        &state.role,
        &state.turn.id,
        &prepared.spec,
    ))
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
