use super::*;
use daemon::lock_record::{self, StartPhase};
use restart::restore_startup;
#[cfg(test)]
pub(in crate::lean::core) use restart::resume_unfinished_final_audits;
#[cfg(test)]
use std::cell::Cell;
use std::fs::{self, File};

mod hold;
mod restart;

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
        // Not earlier: it would start rechecks that the start may have to hold.
        spawn_native_reaper(&core);
        Ok(core)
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

/// How long a start waits for the state to be let go. A daemon frees it by
/// ending its process, which its successor waits for before it starts. A test
/// opens the state again in the same process, where another thread may still be
/// closing the old core, and that takes long on a busy machine.
const LOCK_WAIT: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 60 } else { 2 });

fn acquire_lock(lock: &std::fs::File, state: &Path) -> Result<()> {
    let deadline = std::time::Instant::now() + LOCK_WAIT;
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
    terminal::remove_leftovers(state)?;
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
        previews: Default::default(),
    });
    core.weak.set(Arc::downgrade(&core)).ok();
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
        let mut swept = false;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let Some(core) = weak.upgrade() else { break };
            if !std::mem::replace(&mut swept, true) {
                core.sweep_approved_tasks();
            }
            let _ = core.native.reap_idle();
            core.drain_worktree_cleanup();
            core.finish_idle_sessions();
        }
    });
}
