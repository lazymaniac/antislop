//! What a start does with the work that the previous process left in flight.

use super::{InterruptedWork, Startup};
use crate::lean::core::worktree::paths::release_settled_views;
use crate::lean::daemon::activation;
use crate::lean::*;
use std::collections::BTreeSet;

const RESTART_HOLD_NOTICE: &str = "the daemon restarted while this session had work in progress; \
     the session is paused so you can change the configuration first. \
     Continue the session to resume the interrupted work";

pub(super) fn restore_startup(
    core: &Arc<Core>,
    interrupted: InterruptedWork,
    startup: Startup,
) -> Result<()> {
    restore_records(core)?;
    let reviews = core.mark_running_reviews_interrupted()?;
    // Confirm a runtime handoff before registering any plan runner. Otherwise
    // a runner can exit on the pending marker just as confirmation resumes it.
    let accepting = !activation::pending(core) && !core.state.join("stopped").exists();
    let runnable = if accepting {
        requeue_interrupted(core, &interrupted.plans)
    } else {
        Vec::new()
    };
    if accepting && startup == Startup::Hold {
        hold_interrupted_work(core, &interrupted, &runnable, &reviews)?;
    }
    wake_where(core, awaits_planning)?;
    if accepting {
        // First, before anything that keeps a review from taking its slot.
        resume_reviews(core, &reviews)?;
        resume_work(core, &interrupted.cut_off, &runnable)?;
    }
    Ok(())
}

fn restore_records(core: &Arc<Core>) -> Result<()> {
    activation::recover(core)?;
    core.restore_session_branches()?;
    core.store.interrupt_revision_jobs()?;
    if let Err(error) = release_settled_views(&core.store, &core.state) {
        eprintln!("antislop: settled task checkouts were not removed: {error}");
    }
    core.remove_review_leftovers();
    finish_interviews(core)
}

fn resume_work(core: &Arc<Core>, cut_off: &[String], plans: &[(String, String)]) -> Result<()> {
    resume_cut_off(core, cut_off)?;
    resume_interrupted(core, plans)?;
    // The fresh session a recorded reframing still waits for.
    wake_where(core, |core, conversation| {
        Ok(core.reframing_handoff_due(conversation)?.is_some())
    })?;
    answer_pending_mail(core)?;
    core.replay_delivered_answers()
}

fn resume_reviews(core: &Arc<Core>, reviews: &[(String, String)]) -> Result<()> {
    for (conversation, review) in reviews {
        if !core.store.paused(conversation)? {
            core.resume_code_review(conversation, review);
        }
    }
    Ok(())
}

fn finish_interviews(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.conversations()? {
        if let Err(error) = core.store.finish_interview(&conversation.id) {
            core.notice(
                &conversation.id,
                &format!("could not restore conversation: {error}"),
            );
        }
    }
    Ok(())
}

fn awaits_planning(core: &Arc<Core>, conversation: &str) -> Result<bool> {
    Ok(core.store.workflow(conversation)?.planning() && core.unanswered(conversation)?.is_some())
}

/// Pauses every conversation whose work this start would otherwise resume,
/// and tells the user why it waits.
fn hold_interrupted_work(
    core: &Arc<Core>,
    interrupted: &InterruptedWork,
    runnable: &[(String, String)],
    reviews: &[(String, String)],
) -> Result<()> {
    let mut held: BTreeSet<String> = interrupted.cut_off.iter().cloned().collect();
    held.extend(interrupted.running.iter().cloned());
    let keyed = runnable.iter().chain(reviews);
    held.extend(keyed.map(|(conversation, _)| conversation.clone()));
    held.extend(core.store.pending_mail_conversations()?);
    for conversation in core.store.conversations()? {
        if core.reframing_handoff_due(&conversation.id)?.is_some()
            || core.delivered_answers_pending(&conversation.id)?
        {
            held.insert(conversation.id);
        }
    }
    held.iter()
        .try_for_each(|conversation| pause_for_restart(core, conversation))
}

fn pause_for_restart(core: &Arc<Core>, conversation: &str) -> Result<()> {
    if !core.store.paused(conversation)? {
        core.store.set_paused(conversation, true)?;
        core.notice(conversation, RESTART_HOLD_NOTICE);
    }
    Ok(())
}

/// Wakes every conversation `due` selects, unless the user paused it.
fn wake_where(core: &Arc<Core>, due: impl Fn(&Arc<Core>, &str) -> Result<bool>) -> Result<()> {
    for conversation in core.store.conversations()? {
        let pending = due(core, &conversation.id)
            .and_then(|pending| Ok(pending && !core.store.paused(&conversation.id)?));
        match pending {
            Ok(true) => core.wake(&conversation.id),
            Ok(false) => {}
            Err(error) => core.notice(
                &conversation.id,
                &format!("could not restore conversation: {error}"),
            ),
        }
    }
    Ok(())
}

fn resume_cut_off(core: &Arc<Core>, conversations: &[String]) -> Result<()> {
    for conversation in conversations {
        if !core.store.paused(conversation)? {
            core.wake(conversation);
        }
    }
    Ok(())
}

/// Requeues the plans whose work the restart interrupted and returns those
/// that can continue. Only a conversation's current plan runs again, and only
/// the work that was cut off: tasks waiting for an answer or handed to the
/// orchestrator or the user stay as they were.
fn requeue_interrupted(core: &Arc<Core>, plans: &[(String, String)]) -> Vec<(String, String)> {
    let mut runnable = Vec::new();
    for (conversation, plan) in plans {
        let requeued = core.store.accepted_plan(conversation).and_then(|current| {
            if current.as_deref() != Some(plan.as_str()) {
                return Ok(false);
            }
            core.store.requeue_after_restart(conversation, plan)?;
            // Queued work may be held by dependencies or explicit deferral.
            // A restart alone must not re-announce those blockers or wake a
            // coordinator when no worker can actually continue.
            core.has_runnable_dependents(plan)
        });
        match requeued {
            Ok(true) => runnable.push((conversation.clone(), plan.clone())),
            Ok(false) => {}
            Err(error) => core.notice(
                conversation,
                &format!("could not resume plan {plan}: {error}"),
            ),
        }
    }
    runnable
}

fn resume_interrupted(core: &Arc<Core>, plans: &[(String, String)]) -> Result<()> {
    for (conversation, plan) in plans {
        if core.store.paused(conversation)? {
            continue;
        }
        if let Err(error) = core.maybe_continue_plan(conversation, plan) {
            core.notice(
                conversation,
                &format!("could not resume plan {plan}: {error}"),
            );
        }
    }
    Ok(())
}

fn answer_pending_mail(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.pending_mail_conversations()? {
        if core.store.paused(&conversation)? {
            continue;
        }
        core.wake(&conversation);
        core.resume_agent_reviews(&conversation)?;
    }
    Ok(())
}
