//! What a recovered turn's result does while its conversation is paused. A
//! restart hold lets a reply through, since storing it starts no agent; every
//! other result waits for the user's continue.

use super::*;

pub(super) fn stores_at_once(core: &Core, parked: &ParkedTurn, settled: &Settled) -> Result<bool> {
    let conversation = parked.context.conversation.as_str();
    Ok(!settled.before_start
        && is_reply(parked, settled)
        && core.store.paused(conversation)?
        && !core.store.paused_by_user(conversation)?)
}

/// An orchestrator reply, or a planner reply that is not a submitted plan.
fn is_reply(parked: &ParkedTurn, settled: &Settled) -> bool {
    match parked.continuation {
        Continuation::Orchestration => true,
        Continuation::Planning => !settled
            .answer
            .as_deref()
            .is_some_and(|answer| matches!(TurnResult::decode(answer), TurnResult::Plan { .. })),
        _ => false,
    }
}

pub(super) fn wait_for_continue(
    core: &Core,
    conversation: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    while core.store.paused(conversation)? && !cancel.load(Ordering::SeqCst) {
        std::thread::sleep(park::TICK);
    }
    Ok(())
}

/// Answers what the user sent since this start, which the recovered wait held
/// back; a held conversation answers its user before any continue.
pub(super) fn answer_new_messages(
    core: &Arc<Core>,
    conversation: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    if core.store.user_wrote_since(conversation, core.opened_ms)? {
        core.wake_unless(conversation, cancel);
    }
    Ok(())
}
