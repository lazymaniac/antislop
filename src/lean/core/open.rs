use super::*;
use crate::lean::daemon::activation;
use std::collections::BTreeSet;

/// Work the previous process left in flight.
struct InterruptedWork {
    /// Conversations whose orchestrator turn was cut off.
    cut_off: Vec<String>,
    /// Conversations and plans with unfinished tasks.
    plans: Vec<(String, String)>,
    /// Conversations with any agent turn running when the process stopped.
    running: Vec<String>,
}

const RESTART_HOLD_NOTICE: &str = "the daemon restarted while this session had work in progress; \
     the session is paused so you can change the configuration first. \
     Continue the session to resume the interrupted work";

/// What a start does with work that the previous process left in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    /// Continue the interrupted work at once.
    Resume,
    /// Pause each conversation with interrupted work, so the user can change
    /// the configuration before any agent starts; continuing it resumes the
    /// work with the configuration current at that moment.
    Hold,
}

impl Core {
    pub fn open(state: &Path, config: Config) -> Result<Arc<Self>> {
        Self::open_with(state, config, Startup::Resume)
    }

    pub fn open_with(state: &Path, config: Config, startup: Startup) -> Result<Arc<Self>> {
        let lock = state_lock(state)?;
        let store = Store::open(&state.join("core.db"))?;
        let interrupted = recover_agents_and_turns(&store, state)?;
        let core = make_core(state, config, store, lock)?;
        restore_startup(&core, interrupted, startup)?;
        Ok(core)
    }

    /// Starts the work a paused conversation holds back: the interrupted
    /// plan, unfinished automatic final audit, unanswered orchestration,
    /// pending agent mail and delivered answers. Each step is a no-op when
    /// its work already runs.
    pub(in crate::lean) fn resume_held_work(self: &Arc<Self>, conversation: &str) -> Result<()> {
        let _restarting = self.locks.restarting.lock().expect("restart mutex");
        self.resume_interrupted_reviews(conversation)?;
        if let Some(plan) = self.store.accepted_plan(conversation)?
            && self.has_continuable_work(conversation, &plan)?
        {
            self.maybe_continue_plan(conversation, &plan)?;
        }
        if self.pending_orchestration(conversation)?.is_some()
            || self.store.committed_reply(conversation)?.is_some()
        {
            self.wake(conversation);
        }
        if self
            .store
            .pending_mail_conversations()?
            .iter()
            .any(|pending| pending == conversation)
        {
            self.wake(conversation);
            self.resume_agent_reviews(conversation)?;
        }
        if self.delivered_answers_pending(conversation)? {
            self.resume_delivered_answer(conversation);
        }
        Ok(())
    }
}

fn state_lock(state: &Path) -> Result<std::fs::File> {
    daemon::private_directory(state)?;
    write_state_gitignore(state)?;
    let lock = open_lock_file(state)?;
    acquire_lock(&lock, state)?;
    record_lock_owner(&lock)?;
    Ok(lock)
}

/// The holder's pid lets a frontend name a daemon it cannot reach.
fn record_lock_owner(lock: &std::fs::File) -> Result<()> {
    use std::os::unix::fs::FileExt;
    lock.set_len(0)?;
    lock.write_all_at(format!("{}\n", std::process::id()).as_bytes(), 0)?;
    Ok(())
}

fn write_state_gitignore(state: &Path) -> Result<()> {
    let ignore = state.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(ignore, "*\n")?;
    }
    Ok(())
}

fn open_lock_file(state: &Path) -> Result<std::fs::File> {
    Ok(std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(state.join("core.lock"))?)
}

fn acquire_lock(lock: &std::fs::File, state: &Path) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !try_lock(lock) {
        require(
            std::time::Instant::now() < deadline,
            &match daemon::state_lock_owner(state) {
                Some(pid) => format!(
                    "another antislop process (pid {pid}) owns {}",
                    state.display()
                ),
                None => format!("another antislop process owns {}", state.display()),
            },
        )?;
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(())
}

fn try_lock(lock: &std::fs::File) -> bool {
    // SAFETY: the descriptor remains owned by Core for the lock's lifetime.
    unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(lock),
            libc::LOCK_EX | libc::LOCK_NB,
        ) == 0
    }
}

fn recover_agents_and_turns(store: &Store, state: &Path) -> Result<InterruptedWork> {
    native::recover(store, state)?;
    reap_orphaned_agents(store)?;
    let running = store
        .db()
        .prepare("SELECT DISTINCT conversation_id FROM turns WHERE status='running' AND NOT EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=turns.id) AND NOT EXISTS(SELECT 1 FROM workflow_cancellations c WHERE c.owner_kind='turn' AND c.owner_id=turns.id)")?
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let cut_off = store.interrupt_running_turns()?;
    let plans = store.interrupt_unfinished_tasks()?;
    Ok(InterruptedWork {
        cut_off,
        plans,
        running,
    })
}

fn reap_orphaned_agents(store: &Store) -> Result<()> {
    for (pid, started_ms, provider) in store.running_processes()? {
        agent::reap(pid, started_ms, &provider);
    }
    Ok(())
}

fn make_core(state: &Path, config: Config, store: Store, lock: std::fs::File) -> Result<Arc<Core>> {
    let core = Arc::new(Core {
        store,
        native: native::Registry::default(),
        weak: std::sync::OnceLock::new(),
        _lock: lock,
        execution: core::execution::Execution::new(config.policy.single_agent),
        config: core::state::ConfigState::new(config),
        state: state.canonicalize()?,
        runtime_activation_lock: Mutex::new(()),
        runtime_activation_cancels: Mutex::new(Default::default()),
        opened_ms: store::now_ms(),
        activity: Default::default(),
        revisions: Default::default(),
        worktrees: Default::default(),
        locks: Default::default(),
    });
    core.weak.set(Arc::downgrade(&core)).ok();
    spawn_native_reaper(&core);
    Ok(core)
}

fn spawn_native_reaper(core: &Arc<Core>) {
    let weak = Arc::downgrade(core);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let Some(core) = weak.upgrade() else { break };
            let _ = core.native.reap_idle();
            core.drain_worktree_cleanup();
            core.finish_idle_sessions();
        }
    });
}

fn restore_startup(core: &Arc<Core>, interrupted: InterruptedWork, startup: Startup) -> Result<()> {
    activation::recover(core)?;
    core.restore_session_branches()?;
    core.store.interrupt_revision_jobs()?;
    if let Err(error) =
        crate::lean::core::worktree::paths::release_settled_views(&core.store, &core.state)
    {
        eprintln!("antislop: settled task checkouts were not removed: {error}");
    }
    finish_interviews(core)?;
    // Confirm a runtime handoff before registering any plan runner. Otherwise
    // a runner can exit on the pending marker just as confirmation resumes it.
    let accepting = !activation::pending(core) && !core.state.join("stopped").exists();
    let runnable = if accepting {
        requeue_interrupted(core, &interrupted.plans)
    } else {
        Vec::new()
    };
    if startup == Startup::Hold && !activation::pending(core) {
        hold_interrupted_work(core, &interrupted, &runnable)?;
    }
    wake_planning(core)?;
    if accepting {
        let _restarting = core.locks.restarting.lock().expect("restart mutex");
        resume_reviews(core)?;
        resume_cut_off(core, &interrupted.cut_off)?;
        resume_interrupted(core, &runnable)?;
        resume_unfinished_final_audits(core)?;
        answer_pending_mail(core)?;
        core.replay_delivered_answers()?;
    }
    Ok(())
}

fn resume_reviews(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.conversations()? {
        core.resume_interrupted_reviews(&conversation.id)?;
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
) -> Result<()> {
    let mut held: BTreeSet<String> = interrupted.cut_off.iter().cloned().collect();
    held.extend(interrupted.running.iter().cloned());
    held.extend(
        runnable
            .iter()
            .map(|(conversation, _)| conversation.clone()),
    );
    held.extend(core.store.pending_mail_conversations()?);
    held.extend(
        core.store
            .pending_interruption_claims_all()?
            .into_iter()
            .map(|claim| claim.conversation_id),
    );
    for conversation in core.store.conversations()? {
        if core.delivered_answers_pending(&conversation.id)?
            || core
                .unfinished_final_audit_plan(&conversation.id)?
                .is_some()
            || core.unfinished_plan_report_wake(&conversation.id)?
        {
            held.insert(conversation.id);
        }
    }
    for conversation in held {
        if core.store.paused(&conversation)? {
            continue;
        }
        core.store.set_paused(&conversation, true)?;
        core.notice(&conversation, RESTART_HOLD_NOTICE);
    }
    Ok(())
}

fn wake_planning(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.conversations()? {
        let pending = awaits_planning(core, &conversation.id)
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
        if let Err(error) = core.maybe_continue_plan(conversation, plan) {
            core.notice(
                conversation,
                &format!("could not resume plan {plan}: {error}"),
            );
        }
    }
    Ok(())
}

fn resume_unfinished_final_audits(core: &Arc<Core>) -> Result<()> {
    for conversation in core.store.conversations()? {
        if core.store.paused(&conversation.id)? {
            continue;
        }
        if let Some(plan) = core.unfinished_final_audit_plan(&conversation.id)? {
            if let Err(error) = core.maybe_continue_plan(&conversation.id, &plan) {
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
