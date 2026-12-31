//! A manual snapshot review whose reviewer is parked on a provider limit: what
//! runs beside it, and what its outcome may still write.

use super::role_recovery::{init_git_project, stop};
use super::*;
use crate::Result;
use crate::lean::status;
use crate::lean::tasks;
use crate::lean::{RecoveryAction, TaskRecoveryRequest, TaskRecoveryResponse};

#[path = "manual_review/beside.rs"]
mod beside;
#[path = "manual_review/cancel.rs"]
mod cancel;
#[path = "manual_review/held.rs"]
mod held;
#[path = "manual_review/restored.rs"]
mod restored;
#[path = "manual_review/stale.rs"]
mod stale;

const CHANGED: &str =
    "manual recovery files changed after review; review the current working tree again";

type Recovery = JoinHandle<Result<TaskRecoveryResponse>>;

/// A git project whose accepted plan has a task for the user's manual fix and
/// a failed analysis task.
struct Manual {
    harness: Harness,
    project: PathBuf,
    task: store::Task,
    other: store::Task,
}

impl Manual {
    fn new(single_agent: bool) -> Self {
        Self::with(single_agent, "")
    }

    /// `body` runs in the CLI double before it answers.
    fn with(single_agent: bool, body: &str) -> Self {
        let mut harness = Harness::with(ProviderKind::Claude, single_agent, body);
        let project = harness.directory.path().join("repo");
        std::fs::create_dir(&project).unwrap();
        let base = init_git_project(&project);
        harness.conversation = harness.core.store.test_conversation(&project).id;
        let (mut task, mut other) = planned(&harness);
        task.base = Some(base);
        task.status = status::NEEDS_USER.into();
        other.status = status::FAILED.into();
        harness.core.store.update_task(&task).unwrap();
        harness.core.store.update_task(&other).unwrap();
        std::fs::write(project.join("base.txt"), "manual fix\n").unwrap();
        Self {
            harness,
            project,
            task,
            other,
        }
    }

    fn row(&self) -> store::Task {
        let store = &self.harness.core.store;
        store.task_by_id(&self.task.id).unwrap().unwrap()
    }

    fn recover(&self, action: RecoveryAction) -> Result<TaskRecoveryResponse> {
        let request = self.harness.recovery_request(&self.row(), action);
        self.harness.core.recover_task(request)
    }

    fn start_review(&self) -> Recovery {
        let request = self
            .harness
            .recovery_request(&self.row(), RecoveryAction::ReviewManualSnapshot);
        let core = self.harness.core.clone();
        std::thread::spawn(move || core.recover_task(request))
    }

    fn reviewer(&self) -> String {
        format!("reviewer:{}", self.task.id)
    }

    /// A review whose reviewer is parked on a reset hours away.
    fn parked_review(&self) -> (Recovery, String) {
        self.harness.refuse(1, &reset_line());
        let review = self.start_review();
        let turn = self.harness.wait_parked(&self.reviewer());
        (review, turn)
    }

    fn wake(&self, turn: &str) {
        let parked = self.harness.core.store.parked_turn(turn).unwrap().unwrap();
        self.harness.advance_to(parked.reset_at_ms.unwrap() + 500);
    }

    fn assert_parked(&self) {
        assert_eq!(self.harness.status(&self.reviewer()), "parked");
        assert_eq!(self.row().status, status::WAITING);
    }

    /// The details of the manual review events of this conversation.
    fn outcomes(&self) -> Vec<String> {
        self.harness
            .core
            .store
            .events_since(&self.harness.conversation, 0, 500)
            .unwrap()
            .into_iter()
            .filter(|event| event.payload["action"] == tasks::action::REVIEW_MANUAL_SNAPSHOT)
            .map(|event| event.payload["detail"].as_str().unwrap_or_default().into())
            .collect()
    }
}

/// What another owner of the task may have changed in `row`.
fn take_over(manual: &Manual, mut row: store::Task, change: &str) {
    let store = &manual.harness.core.store;
    match change {
        "round" => row.round += 1,
        "result" => row.result = row.base.clone(),
        "status" => row.status = status::COORDINATING.into(),
        _ => {}
    }
    store.update_task(&row).unwrap();
    if change == "generation" {
        store
            .db()
            .execute(
                "INSERT INTO task_inputs(task_id,generation) VALUES(?1,7)
                   ON CONFLICT(task_id) DO UPDATE SET generation=generation+7",
                [&row.id],
            )
            .unwrap();
    }
}

fn planned(harness: &Harness) -> (store::Task, store::Task) {
    let specs = [
        json!({"id":"manual","title":"Manual","goal":"Manual fix","change_kind":"code",
            "kind":"implementation","acceptance_criteria":[{"id":"C1","text":"Fixed"}]}),
        json!({"id":"other","title":"Other","goal":"List more","change_kind":"none",
            "kind":"analysis","acceptance_criteria":[{"id":"C1","text":"Done"}]}),
    ];
    let store = &harness.core.store;
    let mut planned = store.add_plan(&harness.conversation, &specs).unwrap();
    harness.accept(&planned[0].plan_id);
    let other = planned.remove(1);
    (planned.remove(0), other)
}

fn join(review: Recovery) -> Result<TaskRecoveryResponse> {
    until("the review ends", || review.is_finished());
    review.join().unwrap()
}

/// Runs `work` on another thread and fails if it waits for a lock.
fn promptly<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let thread = std::thread::spawn(work);
    until(what, || thread.is_finished());
    thread.join().unwrap()
}

impl Harness {
    pub(super) fn recovery_request(
        &self,
        task: &store::Task,
        action: RecoveryAction,
    ) -> TaskRecoveryRequest {
        TaskRecoveryRequest {
            conversation: self.conversation.clone(),
            plan: task.plan_id.clone(),
            task: task.id.clone(),
            action,
            freshness_token: self
                .core
                .task_freshness_token(&self.conversation, &task.plan_id, &task.id)
                .unwrap(),
            message: Some("Try again".into()),
            consent_files: None,
        }
    }
}
