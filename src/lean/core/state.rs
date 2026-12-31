//! Core's in-memory state, grouped by concern. Nothing here is durable:
//! a restart rebuilds it from the store.

use super::super::*;
use super::code_review::Slot;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicU64;
use std::sync::{MutexGuard, Weak};

/// The live configuration and how it is replaced.
pub(in crate::lean) struct ConfigState {
    pub(in crate::lean::core) current: RwLock<Arc<Config>>,
    /// Serializes configuration updates.
    pub(in crate::lean::core) update: Mutex<()>,
    /// Modification time of the configuration file last loaded.
    pub(in crate::lean::core) modified: AtomicU64,
}

impl ConfigState {
    pub(in crate::lean) fn new(config: Config) -> Self {
        Self {
            current: RwLock::new(Arc::new(config)),
            update: Mutex::new(()),
            modified: AtomicU64::new(0),
        }
    }

    /// Held while the configuration file is read or replaced.
    pub(in crate::lean) fn updating(&self) -> MutexGuard<'_, ()> {
        self.update
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Modification time of the configuration file last loaded.
    pub(in crate::lean) fn modified(&self) -> u64 {
        self.modified.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(in crate::lean) fn set_modified(&self, modified: u64) {
        self.modified
            .store(modified, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(in crate::lean::core) struct RecoveredResult {
    pub(in crate::lean::core) plan: Option<String>,
    pub(in crate::lean::core) generation: Option<i64>,
    pub(in crate::lean::core) answer: Option<String>,
    /// Set when the work the answer is kept for was cancelled: whoever takes
    /// it gets no answer, and starts no turn instead.
    pub(in crate::lean::core) cancel: Arc<AtomicBool>,
    pub(in crate::lean::core) turn: String,
}

type CancellationFlags = HashMap<String, Arc<AtomicBool>>;
type TaskCancellations = HashMap<String, (String, Arc<AtomicBool>)>;
type RevisionViews = HashMap<String, Option<(String, i64)>>;
type RecoveredResults = HashMap<(String, String), RecoveredResult>;

/// Work running per conversation and the flags that cancel it.
#[derive(Default)]
pub(in crate::lean) struct Activity {
    /// Conversations with an orchestrator loop running, and its cancel flag.
    pub(in crate::lean::core) running: Mutex<CancellationFlags>,
    /// Scoped preparation/recovery work participates in handoff and deletion.
    pub(in crate::lean::core) operations: Mutex<HashMap<String, ScopedOperation>>,
    /// Conversations with a plan running, and its cancel flag.
    pub(in crate::lean::core) plans: Mutex<CancellationFlags>,
    /// Conversations with a code review the user asked for, and its flag.
    pub(in crate::lean::core) reviews: Mutex<CancellationFlags>,
    /// The review jobs that hold such a slot, by review id.
    pub(in crate::lean::core) code_reviews: Mutex<HashMap<String, Weak<Slot>>>,
    pub(in crate::lean::core) agent_reviews: Mutex<CancellationFlags>,
    /// Tasks whose manual snapshot review runs in this process, by the
    /// operation that reviews them.
    manual_reviews: Mutex<HashMap<String, String>>,
    /// Active task processes can be cancelled independently.
    pub(in crate::lean::core) task_cancels: Mutex<TaskCancellations>,
    pub(in crate::lean::core) task_restarts: Mutex<HashMap<String, TaskRecoveryRequest>>,
    /// Conversations removing their finished session's checkouts, and the flag.
    pub(in crate::lean) finishing: Mutex<CancellationFlags>,
    /// Set once the daemon stops; ends the waits of the task clean-up.
    pub(in crate::lean::core) stopping: Arc<AtomicBool>,
    /// Finished sessions keep their checkouts while this is set.
    pub(in crate::lean::core) keep_finished: AtomicBool,
    recovered: Mutex<HashMap<String, (String, String)>>,
    pub(in crate::lean::core) recovered_results: Mutex<RecoveredResults>,
    /// The blocked report last handed to each conversation's orchestrator,
    /// so that an unchanged block is told once.
    pub(in crate::lean::core) blocked_seen: Mutex<HashMap<String, String>>,
}

/// Plan revisions in flight.
#[derive(Default)]
pub(in crate::lean) struct RevisionState {
    revising: Mutex<BTreeSet<String>>,
    pub(in crate::lean::core) jobs: Mutex<CancellationFlags>,
    /// Per conversation, the plan and revision its orchestrator was last
    /// shown; `revise_plan` edits exactly that graph.
    views: Mutex<RevisionViews>,
}

impl RevisionState {
    #[track_caller]
    pub(super) fn lock_revising(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.revising.lock().expect("revision mutex")
    }

    #[track_caller]
    pub(super) fn lock_jobs(&self) -> MutexGuard<'_, CancellationFlags> {
        self.jobs.lock().expect("revision jobs mutex")
    }

    #[track_caller]
    pub(super) fn lock_views(&self) -> MutexGuard<'_, RevisionViews> {
        self.views.lock().expect("revision views mutex")
    }

    /// Whether a revision of the plan in `conversation` is being reviewed.
    pub(in crate::lean) fn running(&self, conversation: &str) -> bool {
        has(&self.jobs, conversation)
    }
}

/// Task worktrees in use and those waiting to be cleaned up.
#[derive(Default)]
pub(in crate::lean) struct WorktreeState {
    pub(in crate::lean::core) cleanup: Mutex<BTreeSet<String>>,
    pub(in crate::lean::core) cleanup_notes: Mutex<HashMap<String, String>>,
    pub(in crate::lean::core) leases:
        Mutex<HashMap<PathBuf, crate::lean::core::worktree::cleanup::WorktreeLeaseState>>,
    pub(in crate::lean::core) lease_changed: std::sync::Condvar,
    /// What deleted sessions left, found when the state was opened.
    pub(in crate::lean) leftovers: std::sync::OnceLock<String>,
}

/// Locks that serialize work across conversations.
#[derive(Default)]
pub(in crate::lean) struct Locks {
    /// Writers land on the user's branch one at a time.
    pub(in crate::lean::core) integrating: Mutex<()>,
    pub(in crate::lean::core) graph_updates: Mutex<()>,
    /// One verification runs at a time.
    pub(in crate::lean::core) verifying: Mutex<()>,
    pub(in crate::lean::core) turns: Mutex<mail::TurnLocks>,
    /// Serializes message commits and orchestrator starts with session deletion
    /// and the final runtime handoff.
    pub(in crate::lean) session_lifecycle: Mutex<()>,
    pub(in crate::lean) restarting: Mutex<()>,
}

fn has(map: &Mutex<HashMap<String, impl Sized>>, key: &str) -> bool {
    map.lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains_key(key)
}

pub(in crate::lean::core) struct ScopedOperation {
    pub conversation: String,
    pub task: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

pub(in crate::lean) struct OperationLease<'a> {
    core: &'a Core,
    id: String,
    pub(in crate::lean) cancel: Arc<AtomicBool>,
}
impl OperationLease<'_> {
    pub(in crate::lean) fn bind_task(&self, task: &str) {
        if let Some(operation) = self.core.activity.lock_operations().get_mut(&self.id) {
            operation.task = Some(task.into());
        }
    }

    /// Marks `task` as under manual review until this operation ends.
    pub(in crate::lean) fn claim_review(&self, task: &str) {
        self.core
            .activity
            .lock_manual_reviews()
            .insert(self.id.clone(), task.into());
    }
}
impl Drop for OperationLease<'_> {
    fn drop(&mut self) {
        self.core.activity.lock_manual_reviews().remove(&self.id);
        self.core.activity.lock_operations().remove(&self.id);
    }
}
impl Core {
    #[track_caller]
    pub(in crate::lean) fn lock_activation(&self) -> MutexGuard<'_, ()> {
        self.runtime_activation_lock
            .lock()
            .expect("runtime activation mutex")
    }
    #[track_caller]
    pub(in crate::lean) fn lock_activation_cancels(&self) -> MutexGuard<'_, CancellationFlags> {
        self.runtime_activation_cancels
            .lock()
            .expect("activation cancellations")
    }

    /// Cleanup removes the session's checkouts, so no work starts in them until
    /// it ends. Callers hold the lifecycle admission fence.
    pub(in crate::lean) fn require_not_finishing(&self, conversation: &str) -> Result<()> {
        require(
            !self.activity.lock_finishing().contains_key(conversation),
            "the session is finalizing its result; retry when cleanup finishes",
        )
    }
    /// Work registration callers hold the lifecycle admission fence.
    pub(in crate::lean) fn require_accepting(&self) -> Result<()> {
        require(
            !daemon::activation::pending(self) && !self.state.join("stopped").exists(),
            "runtime is switching or stopping; retry after readiness is confirmed",
        )
    }
    pub(in crate::lean) fn fenced(&self) -> bool {
        self.state.join("stopped").exists()
    }
    pub(in crate::lean) fn cancel_task_operations(&self, conversation: &str, task: &str) -> usize {
        self.activity
            .lock_operations()
            .values()
            .filter(|operation| {
                if operation.conversation == conversation && operation.task.as_deref() == Some(task)
                {
                    operation.cancel.store(true, Ordering::SeqCst);
                    true
                } else {
                    false
                }
            })
            .count()
    }
    /// The daemon stops: all work that may wait for a worktree is cancelled.
    pub(in crate::lean) fn cancel_operations(&self) {
        let activity = &self.activity;
        activity.stopping.store(true, Ordering::SeqCst);
        for operation in activity.operations.lock().expect("operations").values() {
            operation.cancel.store(true, Ordering::SeqCst);
        }
        for (_, cancel) in activity.task_cancels.lock().expect("tasks").values() {
            cancel.store(true, Ordering::SeqCst);
        }
        for flags in [
            &activity.plans,
            &activity.running,
            &activity.agent_reviews,
            &activity.finishing,
        ] {
            for cancel in flags.lock().expect("flags mutex").values() {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    }
    pub(in crate::lean) fn operation(&self, conversation: &str) -> Result<OperationLease<'_>> {
        let _lifecycle = self.locks.lifecycle();
        self.require_accepting()?;
        self.require_not_finishing(conversation)?;
        let id = crate::id();
        let cancel = Arc::new(AtomicBool::new(false));
        self.activity.lock_operations().insert(
            id.clone(),
            ScopedOperation {
                conversation: conversation.into(),
                task: None,
                cancel: cancel.clone(),
            },
        );
        Ok(OperationLease {
            core: self,
            id,
            cancel,
        })
    }
}

impl Locks {
    pub(in crate::lean) fn primary(&self, project: &Path) -> Result<Arc<Mutex<()>>> {
        Ok(self.turn(&project.canonicalize()?.to_string_lossy(), "primary-tree"))
    }
    pub(in crate::lean) fn source(&self, conversation: &str) -> Arc<Mutex<()>> {
        self.turn(conversation, "source-scope")
    }

    pub(in crate::lean) fn lifecycle(&self) -> MutexGuard<'_, ()> {
        self.session_lifecycle
            .lock()
            .expect("session lifecycle mutex")
    }

    /// Held while a change lands on the user's branch or the scope it
    /// lands into is read.
    pub(in crate::lean) fn integration(&self) -> MutexGuard<'_, ()> {
        self.integrating.lock().expect("integration mutex")
    }

    /// The lock one role's turns in `conversation` take, shared while
    /// anyone holds it.
    pub(in crate::lean) fn turn(&self, conversation: &str, role: &str) -> Arc<Mutex<()>> {
        let mut locks = self.turns.lock().unwrap_or_else(|error| error.into_inner());
        // Weak entries must not accumulate with completed historical sessions.
        locks.retain(|_, lock| lock.strong_count() > 0);
        let key = (conversation.to_owned(), role.to_owned());
        if let Some(lock) = locks.get(&key).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }

    /// Held while the task graph changes.
    pub(in crate::lean) fn graph(&self) -> MutexGuard<'_, ()> {
        self.graph_updates.lock().expect("graph update mutex")
    }
}

impl Activity {
    #[track_caller]
    pub(super) fn lock_running(&self) -> MutexGuard<'_, CancellationFlags> {
        self.running.lock().expect("running mutex")
    }

    #[track_caller]
    pub(super) fn lock_operations(&self) -> MutexGuard<'_, HashMap<String, ScopedOperation>> {
        self.operations.lock().expect("operation leases")
    }

    #[track_caller]
    pub(super) fn lock_plans(&self) -> MutexGuard<'_, CancellationFlags> {
        self.plans.lock().expect("plans mutex")
    }

    #[track_caller]
    pub(super) fn lock_reviews(&self) -> MutexGuard<'_, CancellationFlags> {
        self.reviews.lock().expect("reviews mutex")
    }

    #[track_caller]
    pub(super) fn lock_agent_reviews(&self) -> MutexGuard<'_, CancellationFlags> {
        self.agent_reviews.lock().expect("agent reviews mutex")
    }

    #[track_caller]
    fn lock_manual_reviews(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.manual_reviews.lock().expect("manual reviews")
    }

    #[track_caller]
    pub(super) fn lock_task_cancels(&self) -> MutexGuard<'_, TaskCancellations> {
        self.task_cancels.lock().expect("task cancel mutex")
    }

    #[track_caller]
    pub(super) fn lock_task_restarts(
        &self,
    ) -> MutexGuard<'_, HashMap<String, TaskRecoveryRequest>> {
        self.task_restarts.lock().expect("task restart mutex")
    }

    #[track_caller]
    pub(in crate::lean) fn lock_finishing(&self) -> MutexGuard<'_, CancellationFlags> {
        self.finishing.lock().expect("session finish mutex")
    }

    #[track_caller]
    pub(super) fn lock_recovered(&self) -> MutexGuard<'_, HashMap<String, (String, String)>> {
        self.recovered.lock().expect("recovered parks")
    }

    #[track_caller]
    pub(super) fn lock_recovered_results(&self) -> MutexGuard<'_, RecoveredResults> {
        self.recovered_results.lock().expect("recovered results")
    }

    /// Registers an orchestrator loop for `conversation` and returns its
    /// cancel flag, or `None` when one already runs.
    pub(in crate::lean) fn start_orchestrator(
        &self,
        conversation: &str,
    ) -> Option<Arc<AtomicBool>> {
        let mut running = self.lock_running();
        if running.contains_key(conversation) {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        running.insert(conversation.to_owned(), cancel.clone());
        Some(cancel)
    }

    /// Whether a plan is running in `conversation`.
    pub(in crate::lean) fn plan_running(&self, conversation: &str) -> bool {
        has(&self.plans, conversation)
    }

    /// Whether the orchestrator or the planner has a turn in `conversation`.
    pub(in crate::lean) fn agent_answering(&self, conversation: &str) -> bool {
        has(&self.running, conversation)
    }

    /// Whether a code review the user asked for runs in `conversation`.
    pub(in crate::lean) fn review_running(&self, conversation: &str) -> bool {
        has(&self.reviews, conversation)
    }

    /// Whether an agent review runs under `key`.
    pub(in crate::lean) fn agent_review_running(&self, key: &str) -> bool {
        has(&self.agent_reviews, key)
    }

    /// Whether task `task` is under a manual snapshot review.
    pub(in crate::lean) fn manual_review_running(&self, task: &str) -> bool {
        self.lock_manual_reviews()
            .values()
            .any(|reviewed| reviewed == task)
    }

    /// Whether task `task` has a process running.
    pub(in crate::lean) fn task_running(&self, task: &str) -> bool {
        has(&self.task_cancels, task)
    }

    #[cfg(test)]
    pub(in crate::lean) fn set_plan_running_for_test(&self, conversation: &str, running: bool) {
        set_running_for_test(&self.plans, conversation, running);
    }

    #[cfg(test)]
    pub(in crate::lean) fn set_orchestrator_running_for_test(&self, id: &str, running: bool) {
        set_running_for_test(&self.running, id, running);
    }

    #[cfg(test)]
    pub(in crate::lean) fn set_agent_review_running_for_test(&self, id: &str, running: bool) {
        set_running_for_test(&self.agent_reviews, id, running);
    }
}

#[cfg(test)]
fn set_running_for_test(jobs: &Mutex<CancellationFlags>, conversation: &str, running: bool) {
    let mut jobs = jobs.lock().expect("jobs mutex");
    if running {
        jobs.insert(conversation.to_owned(), Arc::new(AtomicBool::new(false)));
    } else {
        jobs.remove(conversation);
    }
}

impl RevisionState {
    /// The plan and revision a revision in `conversation` is reviewed
    /// against, while one is.
    pub(in crate::lean) fn view(&self, conversation: &str) -> Option<(String, i64)> {
        self.lock_views().get(conversation).cloned().flatten()
    }

    #[cfg(test)]
    pub(in crate::lean) fn set_view_for_test(
        &self,
        conversation: &str,
        view: Option<(String, i64)>,
    ) {
        self.lock_views().insert(conversation.to_owned(), view);
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_reserved_operation_fences_deletion_and_accepts_manual_cancellation() {
        let (dir, core, conversation) = Core::example_session();
        let operation = core.operation(&conversation).unwrap();
        assert!(core.busy());
        assert!(!core.is_idle(&conversation));
        assert!(
            core.delete_session(&conversation, false)
                .unwrap_err()
                .to_string()
                .contains("stop this session")
        );
        core.cancel(&conversation);
        assert!(operation.cancel.load(Ordering::SeqCst));
        drop(operation);
        assert!(!core.busy());
        assert!(core.is_idle(&conversation));
        core.delete_session(&conversation, false).unwrap();
        let retained = core.store.test_conversation(dir.path());
        std::fs::write(core.state.join("stopped"), []).unwrap();
        assert!(core.operation("new-operation").is_err());
        assert!(core.send(&retained.id, "retain my draft").is_err());
        assert!(
            core.store
                .messages_after(&retained.id, 0)
                .unwrap()
                .is_empty()
        );
        assert!(core.start(dir.path()).is_err());
    }

    #[test]
    fn waiting_for_a_conversation_source_scope_holds_no_global_lock() {
        let (dir, core, conversation) = Core::example_session();
        let task=core.store.test_task(&conversation, &json!({"id":"writer","title":"Writer","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Create result","change_kind":"code","kind":"implementation"}));
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        let source = core.locks.source(&conversation);
        let held = source.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = core.clone();
        let root = dir.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(worker.writer_base(&task.plan_id, &spec, &root));
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while core.activity.operations.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(core.busy());
        assert!(!core.is_idle(&conversation));
        assert!(core.locks.graph_updates.try_lock().is_ok());
        assert!(core.locks.integrating.try_lock().is_ok());
        assert!(core.activity.plans.try_lock().is_ok());
        assert!(core.locks.source("another-conversation").try_lock().is_ok());
        core.cancel(&conversation);
        drop(held);
        let error = rx
            .recv_timeout(std::time::Duration::from_secs(120))
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("writer allocation cancelled"));
    }
}
