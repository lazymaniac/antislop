//! What a start does with the work that the previous process left in flight.

use super::{InterruptedWork, Startup, hold::hold_interrupted_work};
use crate::lean::core::worktree::paths::release_settled_views;
use crate::lean::daemon::activation;
use crate::lean::*;
use std::collections::BTreeSet;

pub(super) fn restore_startup(
    core: &Arc<Core>,
    interrupted: InterruptedWork,
    startup: Startup,
) -> Result<()> {
    restore_records(core)?;
    let reviews = core.mark_running_reviews_interrupted()?;
    // Confirm a runtime handoff before registering any plan runner. Otherwise
    // a runner can exit on the pending marker just as confirmation resumes it.
    let accepting = !activation::pending(core) && !core.fenced();
    let runnable = if accepting {
        requeue_interrupted(core, &interrupted.plans)
    } else {
        Vec::new()
    };
    if startup == Startup::Hold && !activation::pending(core) {
        hold_interrupted_work(core, &interrupted, &runnable, &reviews)?;
    }
    if accepting {
        core.restore_parks()?;
    }
    wake_where(core, awaits_planning)?;
    if accepting {
        let _restarting = core.locks.restarting.lock().expect("restart mutex");
        // First, before anything that keeps a review from taking its slot.
        resume_code_reviews(core, &reviews)?;
        resume_work(core, &interrupted.cut_off, &runnable)?;
    }
    Ok(())
}

fn restore_records(core: &Arc<Core>) -> Result<()> {
    activation::recover(core)?;
    // What follows waits for the worktree lock without a cancel signal: the
    // socket is not bound yet, so no stop request can arrive, and no work runs
    // that could hold the lock or be cancelled.
    core.restore_session_branches()?;
    core.store.interrupt_revision_jobs()?;
    if let Err(error) = release_settled_views(&core.store, &core.state) {
        eprintln!("antislop: settled task checkouts were not removed: {error}");
    }
    core.remove_review_leftovers();
    if let Err(error) = core.report_leftovers() {
        eprintln!("antislop: could not look for leftovers of deleted sessions: {error}");
    }
    note_cut_off_fixes(core)?;
    // Before the hold, which keeps back the rechecks of a fix that had ended.
    core.note_ended_fixes();
    finish_interviews(core)
}

/// No plan runner outlives the process, so a fix that had not reached its goal
/// says that it stopped. A plan that runs again clears this.
fn note_cut_off_fixes(core: &Arc<Core>) -> Result<()> {
    for (session, _) in core.store.fixes_awaiting_outcome()? {
        if let Some(plan) = core.store.accepted_plan(&session)? {
            core.note_stopped_fix(&session, &plan);
        }
    }
    Ok(())
}

fn resume_work(core: &Arc<Core>, cut_off: &[String], plans: &[(String, String)]) -> Result<()> {
    for conversation in core.store.conversations()? {
        core.resume_interrupted_reviews(&conversation.id)?;
    }
    resume_cut_off(core, cut_off)?;
    resume_interrupted(core, plans)?;
    resume_unfinished_final_audits(core)?;
    // The fresh session a recorded reframing still waits for.
    wake_where(core, |core, conversation| {
        Ok(core.reframing_handoff_due(conversation)?.is_some())
    })?;
    answer_pending_mail(core)?;
    core.replay_delivered_answers()
}

fn resume_code_reviews(core: &Arc<Core>, reviews: &[(String, String)]) -> Result<()> {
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
    let mut wake: BTreeSet<String> = conversations.iter().cloned().collect();
    for claim in core.store.pending_interruption_claims_all()? {
        if claim.owner_kind == "turn"
            && claim
                .role
                .as_deref()
                .is_some_and(|role| ORCHESTRATION_ROLES.contains(&role))
        {
            wake.insert(claim.conversation_id);
        }
    }
    for conversation in wake {
        if !core.store.paused(&conversation)? {
            core.wake(&conversation);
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
        if let Err(error) = core.continue_interrupted_plan(conversation, plan, || {
            core.has_continuable_work(conversation, plan)
        }) {
            core.notice(
                conversation,
                &format!("could not resume plan {plan}: {error}"),
            );
        }
    }
    Ok(())
}

pub(in crate::lean::core) fn resume_unfinished_final_audits(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.conversations()? {
        if core.store.paused(&conversation.id)? {
            continue;
        }
        if let Some(plan) = core.unfinished_final_audit_plan(&conversation.id)? {
            if let Err(error) = core.continue_interrupted_plan(&conversation.id, &plan, || {
                core.has_continuable_work(&conversation.id, &plan)
            }) {
                core.notice(
                    &conversation.id,
                    &format!("could not resume final audit for plan {plan}: {error}"),
                );
            }
        } else if core.unfinished_plan_report_wake(&conversation.id)? {
            core.wake(&conversation.id);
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
