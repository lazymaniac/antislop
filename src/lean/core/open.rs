use super::*;
use crate::lean::daemon::activation;
use daemon::lock_record::{self, StartPhase};
#[cfg(test)]
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs::{self, File};

mod hold;

/// Work the previous process left in flight.
struct InterruptedWork {
    /// Conversations whose orchestrator turn was cut off.
    cut_off: Vec<String>,
    /// Conversations and plans with unfinished tasks.
    plans: Vec<(String, String)>,
    /// Conversations with any agent turn running when the process stopped.
    running: Vec<String>,
}

/// What a start does with work that the previous process left in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Startup {
    /// Continue the interrupted work at once.
    Resume,
    /// Pause each conversation with interrupted work, so the user can change
    /// the configuration before any agent starts; continuing it resumes the
    /// work with the configuration current at that moment. A turn parked on a
    /// provider limit keeps its launch settings, so it holds nothing and wakes
    /// by itself. In a held conversation a reply it ends with is stored at
    /// once; any other result is applied when the user continues.
    Hold,
}

impl Core {
    pub fn open(state: &Path, config: Config) -> Result<Arc<Self>> {
        Self::open_with(state, config, Startup::Resume)
    }

    pub fn open_with(state: &Path, config: Config, startup: Startup) -> Result<Arc<Self>> {
        daemon::private_directory(state)?;
        Self::open_in(state, config, startup, false)
    }

    pub(in crate::lean) fn open_served(
        state: &Path,
        config: Config,
        startup: Startup,
    ) -> Result<Arc<Self>> {
        if !state.is_dir() {
            return Err(paths::moved(state));
        }
        daemon::check_private_directory(state)?;
        Self::open_in(state, config, startup, true)
    }

    /// The socket is bound: a frontend now asks this daemon, not its lock file.
    pub(in crate::lean) fn mark_serving(&self) -> Result<()> {
        lock_record::record_phase(&self.state_lock, None)
    }

    /// `served`: frontends wait for this start, so it records its phase.
    fn open_in(state: &Path, config: Config, startup: Startup, served: bool) -> Result<Arc<Self>> {
        let lock = state_lock(state)?;
        let record = |phase| match served {
            true => lock_record::record_phase(&lock, Some(phase)),
            false => Ok(()),
        };
        record(StartPhase::Starting)?;
        let store = Store::open(&state.join("core.db"))?;
        let interrupted = recover_agents_and_turns(&store, state)?;
        record(StartPhase::Migrating)?;
        let reports = core::migration::run(&store, state, Default::default())?;
        record(StartPhase::Starting)?;
        let core = make_core(state, config, store, lock)?;
        core::migration::announce(&core, reports);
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
            && !self.continue_interrupted_plan(conversation, &plan, || {
                self.has_continuable_work(conversation, &plan)
            })?
        {
            // No runner will start to find the plan blocked.
            self.drop_blocked_audit(conversation, &self.store.plan(&plan)?);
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
    write_state_gitignore(state)?;
    let lock = paths::open_lock(&state.join("core.lock"))?;
    acquire_lock(&lock, state)?;
    confirm_location(&lock, state)?;
    lock_record::record_owner(&lock)?;
    Ok(lock)
}

fn write_state_gitignore(state: &Path) -> Result<()> {
    let ignore = state.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(ignore, "*\n")?;
    }
    Ok(())
}

fn confirm_location(lock: &File, state: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let held = lock.metadata()?;
    let found = fs::metadata(state.join("core.lock"));
    if found.is_ok_and(|found| (found.dev(), found.ino()) == (held.dev(), held.ino())) {
        Ok(())
    } else {
        Err(paths::moved(state))
    }
}

fn acquire_lock(lock: &std::fs::File, state: &Path) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !paths::try_lock(lock) {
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

fn recover_agents_and_turns(store: &Store, state: &Path) -> Result<InterruptedWork> {
    native::recover(store, state)?;
    reap_orphaned_agents(store)?;
    let running = store.conversations_with_unparked_turns()?;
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
        state_lock: lock,
        execution: core::execution::Execution::new(config.policy.single_agent),
        config: core::state::ConfigState::new(config),
        state: state.canonicalize()?,
        runtime_activation_lock: Mutex::new(()),
        runtime_activation_cancels: Mutex::new(Default::default()),
        opened_ms: store::now_ms(),
        block_clock: Default::default(),
        activity: Default::default(),
        revisions: Default::default(),
        changes: Default::default(),
        worktrees: Default::default(),
        locks: Default::default(),
    });
    core.weak.set(Arc::downgrade(&core)).ok();
    spawn_native_reaper(&core);
    Ok(core)
}

#[cfg(test)]
thread_local! {
    /// Set by a test whose own cleanup calls the thread below would race.
    pub(super) static NO_REAPER: Cell<bool> = const { Cell::new(false) };
}

fn spawn_native_reaper(core: &Arc<Core>) {
    #[cfg(test)]
    if NO_REAPER.get() {
        return;
    }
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
    // Restoring session branches and releasing settled views wait for the
    // worktree lock without a cancel signal: the socket is not bound yet, so no
    // stop request can arrive and no work runs that could be cancelled. Only
    // the clean-up thread can hold the lock then, for one git command.
    core.restore_session_branches()?;
    core.store.interrupt_revision_jobs()?;
    if let Err(error) =
        crate::lean::core::worktree::paths::release_settled_views(&core.store, &core.state)
    {
        eprintln!("antislop: settled task checkouts were not removed: {error}");
    }
    if let Err(error) = core.report_leftovers() {
        eprintln!("antislop: could not look for leftovers of deleted sessions: {error}");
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
        hold::hold_interrupted_work(core, &interrupted, &runnable)?;
    }
    if accepting {
        core.restore_parks()?;
    }
    wake_where(core, awaits_planning)?;
    if accepting {
        let _restarting = core.locks.restarting.lock().expect("restart mutex");
        resume_reviews(core)?;
        resume_cut_off(core, &interrupted.cut_off)?;
        resume_interrupted(core, &runnable)?;
        resume_unfinished_final_audits(core)?;
        // The fresh session a recorded reframing still waits for.
        wake_where(core, |core, conversation| {
            Ok(core.reframing_handoff_due(conversation)?.is_some())
        })?;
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
