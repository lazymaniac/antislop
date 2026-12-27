//! Moving a turn whose provider refused its profile to the chain's next one.
use super::execute::{Attempt, Blocked};
use super::*;
use crate::invalid;
use crate::lean::native::blocks::ProviderBlock;
use crate::lean::store::provider_blocks::{Learned, SwitchOutcome, SwitchRequest};
use crate::lean::turn_result::TurnResult;
use std::fmt::Write;

/// A profile whose provider refused this turn.
pub(in super::super) struct BlockedProfile {
    profile: String,
    block: ProviderBlock,
}

pub(super) enum Next {
    /// The state now holds the successor turn and its profile. `launched` says
    /// whether the attempt it follows started a CLI.
    Attempt {
        launched: bool,
    },
    Finish(Result<agent::Outcome>),
    /// Every profile of the chain was refused; the text says why.
    AllBlocked(String),
}

impl Core {
    pub fn set_block_clock(&self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        let _ = self.block_clock.set(Box::new(clock));
    }

    pub(super) fn block_clock_ms(&self) -> i64 {
        self.block_clock
            .get()
            .map_or_else(store::now_ms, |clock| clock())
    }
}

pub(super) fn block_to_pass_over(
    core: &Core,
    chain: &ProfileChain,
) -> Result<Option<ProviderBlock>> {
    if chain.fallbacks.is_empty() {
        return Ok(None);
    }
    let now = core.block_clock_ms();
    let remembered = |profile: &ResolvedProfile| {
        core.store
            .remembered_block(&rounds::execution_signature(profile)?, now)
    };
    let Some(block) = remembered(&chain.primary)? else {
        return Ok(None);
    };
    for other in &chain.fallbacks {
        if remembered(other)?.is_none() {
            return Ok(Some(block));
        }
    }
    Ok(None)
}

pub(super) fn clear_block_of(core: &Core, state: &TurnState<'_>, started_ms: i64) {
    let Ok(chain) = &state.profile else {
        return;
    };
    let cleared = rounds::execution_signature(&chain.primary)
        .and_then(|signature| core.store.lift_provider_block(&signature, started_ms));
    if let Err(error) = cleared {
        let text = format!(
            "The remembered block of profile {} could not be cleared, so new turns may use \
             its fallback until the block expires: {error}",
            chain.primary.profile
        );
        core.notice(state.conversation, &text);
    }
}

pub(super) fn settle(
    core: &Core,
    state: &mut TurnState<'_>,
    attempt: Attempt,
    events: &TurnEvents<'_>,
    cancel: &AtomicBool,
) -> Next {
    let Attempt {
        outcome,
        blocked,
        launched,
        ..
    } = attempt;
    let (Err(error), Some(blocked)) = (&outcome, blocked) else {
        return Next::Finish(outcome);
    };
    match take_over(core, state, blocked, launched, events, cancel) {
        Ok(Some(next)) => next,
        Ok(None) => Next::Finish(outcome),
        Err(switching) => Next::Finish(Err(invalid(format!(
            "{error}; switching to another agent failed: {switching}"
        )))),
    }
}

/// What follows a blocked attempt; `None` to end the turn with its error.
fn take_over(
    core: &Core,
    state: &mut TurnState<'_>,
    blocked: Blocked,
    launched: bool,
    events: &TurnEvents<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Next>> {
    // A blocked CLI may resume by itself once its limit resets, and two agents
    // must never edit one worktree.
    if launched {
        core.native.retire_role(state.conversation, &state.role)?;
    }
    if stopping(core, cancel) {
        return Ok(None);
    }
    if let Some(result) = core.store.recorded_turn_result(&state.turn.id)? {
        return recorded(&result).map(Some);
    }
    let Ok(chain) = &state.profile else {
        return Ok(None);
    };
    let from = chain.primary.clone();
    let signature = rounds::execution_signature(&from)?;
    let (block, learned, tried) = match blocked {
        Blocked::Now { block, at_ms } => {
            let signature = signature.as_str();
            (block, Some(Learned { signature, at_ms }), true)
        }
        Blocked::Unremembered(block) => (block, None, true),
        Blocked::Remembered(block) => (block, None, false),
    };
    let Some(to) = chain.fallbacks.first().cloned() else {
        state.blocked.push(BlockedProfile {
            profile: from.profile,
            block,
        });
        return Ok(Some(Next::AllBlocked(all_blocked(&state.blocked))));
    };
    setup::wait_until_resumed(core, state.conversation, &state.role, cancel)?;
    if stopping(core, cancel) {
        return Ok(None);
    }
    let provider = agent::name(to.provider);
    let outcome = core.store.switch_turn(SwitchRequest {
        blocked_turn: &state.turn.id,
        role: &state.role,
        from_profile: &from.profile,
        from_provider: &state.provider,
        to_profile: &to.profile,
        to_provider: provider,
        block: &block,
        learned,
        launched,
        prompt_bytes: events.prompt_bytes.get(),
        upto_message: state.turn.upto_message,
        plan_id: state.turn.plan_id.as_deref(),
    })?;
    let successor = match outcome {
        SwitchOutcome::Switched(successor) => successor,
        SwitchOutcome::ResultRecorded(result) => return recorded(&result).map(Some),
    };
    if let Ok(chain) = &mut state.profile {
        chain.primary = chain.fallbacks.remove(0);
        if !tried {
            chain.fallbacks.push(from.clone());
        }
    }
    state.decision = decision_after(state.decision.take(), launched, &from.profile, &block);
    if tried {
        state.blocked.push(BlockedProfile {
            profile: from.profile,
            block,
        });
    }
    state.turn = successor;
    state.provider = provider.into();
    // Another provider's session id means nothing to this one.
    state.resume = None;
    state.replace_session = false;
    Ok(Some(Next::Attempt { launched }))
}

/// What the next agent is told about an earlier session. An agent that follows
/// a stopped CLI is told of the switch instead.
fn decision_after(
    decision: Option<rounds::ResumeDecision>,
    launched: bool,
    profile: &str,
    block: &ProviderBlock,
) -> Option<rounds::ResumeDecision> {
    match decision.filter(|_| !launched)? {
        rounds::ResumeDecision::Reuse { .. } => Some(rounds::ResumeDecision::fresh(format!(
            "profile {profile} is blocked: {}",
            block.reason
        ))),
        fresh => Some(fresh),
    }
}

/// Gives the profile that follows one which started no CLI the session it would
/// continue at a normal turn start. Any other CLI of the role ends before this
/// one is prepared, not now: it may be passed over in turn. Interrupted work
/// whose session is not resumed starts a new one instead.
pub(super) fn continue_own_session(core: &Core, state: &mut TurnState<'_>) -> Result<()> {
    if state.turn.recovery_origin.is_some() {
        state.replace_session = true;
        return Ok(());
    }
    let query = rounds::SessionQuery {
        conversation: state.conversation,
        role: &state.role,
        provider: &state.provider,
        policy: &state.session_policy,
        chain: state.profile.as_ref().ok(),
        cwd: &state.cwd,
        add_dirs: &state.add_dirs,
    };
    let session = setup::resumable_session(core, &query)?;
    (state.resume, state.decision) = (session.resume, session.decision);
    (state.handoff, state.replace_session) = (session.handoff, session.replace_session);
    state.replace_session |=
        !core
            .native
            .holds_session(state.conversation, &state.role, state.resume.as_deref())?;
    Ok(())
}

fn stopping(core: &Core, cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst) || core.require_accepting().is_err()
}

/// The success of a turn that recorded its result before it was blocked.
fn recorded(result: &str) -> Result<Next> {
    let text = serde_json::from_str::<TurnResult>(result)?.encode()?;
    Ok(Next::Finish(Ok(agent::Outcome {
        session: None,
        text,
    })))
}

/// Each reason was redacted and bounded on its own when its block was made.
fn all_blocked(blocked: &[BlockedProfile]) -> String {
    let mut text = format!(
        "{} every profile of this agent was refused by its provider:",
        tasks::ALL_PROFILES_BLOCKED
    );
    for entry in blocked {
        let _ = write!(
            text,
            "\n- {} ({}): {}",
            entry.profile,
            entry.block.cause.name(),
            entry.block.reason
        );
    }
    text
}
