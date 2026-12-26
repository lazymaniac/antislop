//! Which conversations a daemon restart pauses, and what it tells their user.
//! A parked turn keeps its launch settings, so neither it nor the mail in its
//! inbox gives the user anything to change first.

use super::*;
use std::collections::BTreeSet;

const RESTART_HOLD_NOTICE: &str = "the daemon restarted while this session had work in progress; \
     the session is paused so you can change the configuration first. \
     Continue the session to resume the interrupted work";

const PARKED_TURN_NOTE: &str = ". The turn parked on a provider limit still wakes by itself; \
     work after it waits until you continue the session";

/// Pauses every conversation whose work this start would otherwise resume,
/// and tells the user why it waits.
pub(super) fn hold_interrupted_work(
    core: &Arc<Core>,
    interrupted: &InterruptedWork,
    runnable: &[(String, String)],
) -> Result<()> {
    let parked = conversations_of(core, core.store.unsettled_parks(None, None, None)?)?;
    for conversation in held_conversations(core, interrupted, runnable)? {
        if core.store.hold_for_restart(&conversation)? {
            let note = if parked.contains(&conversation) {
                PARKED_TURN_NOTE
            } else {
                ""
            };
            core.notice(&conversation, &format!("{RESTART_HOLD_NOTICE}{note}"));
        }
    }
    Ok(())
}

fn held_conversations(
    core: &Arc<Core>,
    interrupted: &InterruptedWork,
    runnable: &[(String, String)],
) -> Result<BTreeSet<String>> {
    let mut held: BTreeSet<String> = interrupted.cut_off.iter().cloned().collect();
    held.extend(interrupted.running.iter().cloned());
    held.extend(
        runnable
            .iter()
            .map(|(conversation, _)| conversation.clone()),
    );
    held.extend(core.store.conversations_with_unparked_mail()?);
    held.extend(conversations_of(core, core.unapplied_parks()?)?);
    held.extend(
        core.store
            .pending_interruption_claims_all()?
            .into_iter()
            .map(|claim| claim.conversation_id),
    );
    for conversation in core.store.conversations()? {
        if core.reframing_handoff_due(&conversation.id)?.is_some()
            || core.delivered_answers_pending(&conversation.id)?
            || core
                .unfinished_final_audit_plan(&conversation.id)?
                .is_some()
            || core.unfinished_plan_report_wake(&conversation.id)?
        {
            held.insert(conversation.id);
        }
    }
    Ok(held)
}

fn conversations_of(core: &Core, turns: Vec<String>) -> Result<BTreeSet<String>> {
    let mut conversations = BTreeSet::new();
    for turn in turns {
        if let Some(parked) = core.store.parked_turn(&turn)? {
            conversations.insert(parked.context.conversation);
        }
    }
    Ok(conversations)
}
