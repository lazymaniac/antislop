//! Running a prepared agent's CLI, and starting it again when it fails before it
//! took the prompt.

use super::super::*;
use super::park::{ParkedRun, Send};
use super::{
    AttemptContext, PreparedAgent, check_task_inputs, prompt, refused_resume, start_fresh,
    tool_handler,
};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::launch;
use crate::lean::native::blocks::ProviderBlock;
use crate::lean::native::session::fallback;
use crate::lean::prompt_context::SessionContext;
use std::thread;
use std::time::Duration;

/// A failed CLI run, with the provider's block when that is what failed it.
pub(super) struct FailedRun {
    pub(super) error: Error,
    pub(super) block: Option<ProviderBlock>,
    /// The CLI was replaced, and the replacement needs a prompt of its own.
    pub(super) prompt_outdated: bool,
}

impl From<Error> for FailedRun {
    fn from(error: Error) -> Self {
        Self {
            error,
            block: None,
            prompt_outdated: false,
        }
    }
}

/// Runs the turn on a prepared agent, with a new prompt for every CLI that
/// needs one.
pub(super) fn run_profile(
    context: &AttemptContext<'_>,
    state: &mut TurnState<'_>,
    mut prepared: PreparedAgent,
    prompt: &mut impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
) -> std::result::Result<agent::Outcome, FailedRun> {
    let (core, events) = (context.core, context.events);
    announce_execution_started(state, events)?;
    loop {
        match run_prompt(context, state, &mut prepared, prompt) {
            // Its replacement is prepared; the next round writes its prompt.
            Err(failed) if failed.prompt_outdated => {}
            Err(failed)
                if refused_resume(state, &prepared, &failed.error, events, context.cancel) =>
            {
                start_fresh(core, state, &mut prepared, events, &failed.error)?;
            }
            ended => return ended,
        }
    }
}

fn run_prompt(
    context: &AttemptContext<'_>,
    state: &TurnState<'_>,
    prepared: &mut PreparedAgent,
    prompt: &mut impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
) -> std::result::Result<agent::Outcome, FailedRun> {
    let core = context.core;
    let relies_on_live_cli = prompt::relies_on_live_cli(core, state)?;
    let (text, inputs) = write_prompt(context, state, &prepared.spec, prompt)?;
    let inputs = Arc::new(Mutex::new(inputs));
    let turn = ParkedRun {
        core,
        state,
        inputs: &inputs,
        handler: &tool_handler(core, state, inputs.clone()),
        cancel: context.cancel,
        events: context.events,
        prompt: &text,
        relies_on_live_cli,
        caller: context.caller,
    };
    let ended = run_cli(&turn, prepared);
    *inputs.lock().expect("turn inputs mutex") = TurnInputs::default();
    ended
}

fn write_prompt(
    context: &AttemptContext<'_>,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    prompt: &mut impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
) -> Result<(String, TurnInputs)> {
    let (core, events) = (context.core, context.events);
    let mut inputs = TurnInputs::default();
    let switched = !state.blocked.is_empty();
    let text = prompt::prepare_prompt(core, state, spec, switched, prompt, &mut inputs)?;
    events.prompt_bytes.set(Some(text.len()));
    check_task_inputs(core, &state.role)?;
    events.announce("agent", json!({"type":"prompt", "text": text}));
    Ok((text, inputs))
}

pub(super) fn run_cli(
    turn: &ParkedRun<'_>,
    prepared: &mut PreparedAgent,
) -> std::result::Result<agent::Outcome, FailedRun> {
    turn.core
        .store
        .prepare_submission(&turn.state.turn.id, turn.prompt)?;
    turn.attach(prepared)?;
    drive(turn, prepared, Send::original(turn.prompt))
}

/// Types `send` into the attached session and sees the turn through to its
/// result. A provider limit ends the run of a profile with a fallback; any
/// other parks and wakes as often as the provider requires.
pub(super) fn drive(
    turn: &ParkedRun<'_>,
    prepared: &mut PreparedAgent,
    mut send: Send,
) -> std::result::Result<agent::Outcome, FailedRun> {
    let ParkedRun {
        core,
        state,
        cancel,
        events,
        ..
    } = *turn;
    let mut attempts: u32 = 0;
    loop {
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
                    return Err(error.into());
                }
            },
            Err(error) => match turn.refused_after_move(prepared, &error)? {
                Some(refusal) => return Err(refusal.into()),
                None => Err(error),
            },
        };
        if let Err(error) = &result {
            record_session_of_failure(turn, prepared, error)?;
            if refused_resume(state, prepared, error, events, cancel) {
                return result.map_err(FailedRun::from);
            }
        }
        if !should_retry(state, &prepared.native, &result, attempts, cancel) {
            return finish_run(core, state, &prepared.native, result, cancel);
        }
        attempts = attempts.saturating_add(1);
        announce_startup_retry(events, attempts);
        if !wait_to_restart(attempts, cancel) {
            return result.map_err(FailedRun::from);
        }
        restart_native(turn, prepared).map_err(|error| {
            let spec = &prepared.spec;
            let switches = state.has_fallback() && !cancel.load(Ordering::SeqCst);
            let block =
                switches.then(|| fallback::restart_block(spec.provider, &spec.binary, &error));
            FailedRun {
                block,
                ..error.into()
            }
        })?;
        if turn.relies_on_live_cli {
            return result.map_err(|error| FailedRun {
                prompt_outdated: true,
                ..error.into()
            });
        }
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
    // a closing message. End the process now; the provider session
    // stays recorded, and the role's next turn resumes it.
    if result.is_ok() && !ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
        core.native.retire_role(state.conversation, &state.role)?;
    }
    result.map_err(|error| FailedRun {
        block: block_of_failure(state, native, &error, cancel),
        ..error.into()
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
    turn: &ParkedRun<'_>,
    prepared: &PreparedAgent,
    error: &Error,
) -> Result<()> {
    let ParkedRun {
        core,
        state,
        events,
        ..
    } = *turn;
    if !ORCHESTRATION_ROLES.contains(&state.role.as_str()) {
        return Ok(());
    }
    // A turn that parked keeps its session: it cannot take another.
    let parked_before = events.park_claim.borrow().is_some();
    if !parked_before && is_rejected_session(error, state.resume.as_deref()) {
        let reason = agent::persisted_error(&error.to_string());
        return core.store.retire_session(&state.turn.id, &reason);
    }
    if let Some(identity) = prepared.native.verified_identity()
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

pub(super) fn is_rejected_session(error: &Error, resumed: Option<&str>) -> bool {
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
            "no conversation found",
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

pub(super) fn restart_native(turn: &ParkedRun<'_>, prepared: &mut PreparedAgent) -> Result<()> {
    prepared.native = turn.core.native.prepare_scoped(
        turn.core,
        turn.state.conversation,
        &turn.state.role,
        &prepared.spec,
        &prepared.scope,
    )?;
    // One that needs another prompt is attached by the run that types it.
    if turn.relies_on_live_cli {
        return Ok(());
    }
    turn.attach(prepared)
}
