use super::*;
use restart::restore_startup;

mod restart;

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
        let lock = state_lock(state)?;
        let store = Store::open(&state.join("core.db"))?;
        let interrupted = recover_agents_and_turns(&store, state)?;
        let core = make_core(state, config, store, lock)?;
        restore_startup(&core, interrupted, startup)?;
        // Not earlier: it would start rechecks that the start may have to hold.
        spawn_native_reaper(&core);
        Ok(core)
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
        _lock: lock,
        execution: core::execution::Execution::new(config.policy.single_agent),
        config: core::state::ConfigState::new(config),
        state: state.canonicalize()?,
        runtime_activation_lock: Mutex::new(()),
        runtime_activation_cancels: Mutex::new(Default::default()),
        opened_ms: store::now_ms(),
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
