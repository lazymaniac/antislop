use super::*;
#[cfg(test)]
use std::cell::Cell;
use std::fs::{self, File};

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
        daemon::private_directory(state)?;
        Self::open_in(state, config, startup)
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
        Self::open_in(state, config, startup)
    }

    fn open_in(state: &Path, config: Config, startup: Startup) -> Result<Arc<Self>> {
        let lock = state_lock(state)?;
        let store = Store::open(&state.join("core.db"))?;
        let interrupted = recover_agents_and_turns(&store, state)?;
        let reports = core::migration::run(&store, state, Default::default())?;
        let core = make_core(state, config, store, lock)?;
        core::migration::announce(&core, reports);
        restore_startup(&core, interrupted, startup)?;
        Ok(core)
    }

    /// Starts the work a paused conversation holds back: the interrupted
    /// plan, unanswered orchestration, pending agent mail and delivered
    /// answers. Each step is a no-op when its work already runs.
    pub(in crate::lean) fn resume_held_work(self: &Arc<Self>, conversation: &str) -> Result<()> {
        if let Some(plan) = self.store.accepted_plan(conversation)?
            && self.has_runnable_dependents(&plan)?
        {
            self.maybe_continue_plan(conversation, &plan)?;
        }
        if self.unanswered(conversation)?.is_some() {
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
    let running = store
        .db()
        .prepare("SELECT DISTINCT conversation_id FROM turns WHERE status='running'")?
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
    crate::lean::daemon::activation::recover(core)?;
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
    let accepting =
        !crate::lean::daemon::activation::pending(core) && !core.state.join("stopped").exists();
    let runnable = if accepting {
        requeue_interrupted(core, &interrupted.plans)
    } else {
        Vec::new()
    };
    if accepting && startup == Startup::Hold {
        hold_interrupted_work(core, &interrupted, &runnable)?;
    }
    wake_planning(core)?;
    if accepting {
        resume_cut_off(core, &interrupted.cut_off)?;
        resume_interrupted(core, &runnable)?;
        answer_pending_mail(core)?;
        core.replay_delivered_answers()?;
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
    let mut held: std::collections::BTreeSet<String> =
        interrupted.cut_off.iter().cloned().collect();
    held.extend(interrupted.running.iter().cloned());
    held.extend(
        runnable
            .iter()
            .map(|(conversation, _)| conversation.clone()),
    );
    held.extend(core.store.pending_mail_conversations()?);
    for conversation in core.store.conversations()? {
        if core.delivered_answers_pending(&conversation.id)? {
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
