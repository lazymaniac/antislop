//! Work that would start on the reviewed task while its review is active.

use super::restored::{Left, restart, settled, settled_on};
use super::*;
use crate::lean::Startup;
use crate::lean::store::PlanRevision;
use crate::lean::tasks::TaskContract;

/// Keeps the CLI double busy while its `.gate` file exists.
const GATE: &str =
    "gate = sys.argv[0] + '.gate'\nwhile os.path.exists(gate):\n    time.sleep(0.05)";

/// Fails the CLI double while its `.fail` file exists.
const FAIL: &str = "if os.path.exists(sys.argv[0] + '.fail'):\n    sys.exit(1)";

/// A task whose failed worker turn left its message undelivered, and that the
/// user then fixed by hand.
fn with_older_mail() -> Manual {
    let manual = Manual::with(false, FAIL);
    manual.harness.put(".fail", "");
    manual.message();
    until("the worker turn fails", || {
        manual.row().status == status::FAILED && !manual.harness.core.busy()
    });
    std::fs::remove_file(manual.harness.file(".fail")).unwrap();
    std::fs::write(manual.project.join("base.txt"), "fixed by hand\n").unwrap();
    manual
}

impl Manual {
    /// The approved review stands: consent is possible and no worker started
    /// after `worker`.
    fn assert_verdict_kept(&self, worker: &str) {
        std::thread::sleep(Duration::from_millis(500));
        let row = self.row();
        assert_eq!(row.status, status::NEEDS_USER, "{:?}", row.report);
        assert_eq!(row.verdict.unwrap()["approved"], true);
        assert!(row.feedback.unwrap().get("manual_snapshot").is_some());
        assert_eq!(self.worker().unwrap().id, worker);
    }

    fn worker(&self) -> Option<store::Turn> {
        self.harness.turn(&format!("worker:{}", self.task.id))
    }

    fn message(&self) {
        let core = self.harness.core.clone();
        let conversation = self.harness.conversation.clone();
        let task = self.task.id.clone();
        promptly("a message to the reviewed task", move || {
            core.submit_addressed(&conversation, "Look again", Some(&task))
                .unwrap()
        });
    }

    fn assert_no_worker(&self) {
        std::thread::sleep(Duration::from_millis(500));
        assert!(self.worker().is_none());
    }

    fn assert_worker_gets_the_message(&self) {
        until("the worker gets the message", || {
            let Some(worker) = self.worker() else {
                return false;
            };
            let prompts = self.harness.lines(".prompts");
            prompts
                .iter()
                .any(|line| line.contains(&worker.id) && line.contains("Look again"))
        });
    }
}

#[test]
fn parked_manual_review_message_is_applied_when_the_review_ends() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    manual.message();
    manual.assert_no_worker();
    manual.assert_parked();
    manual.wake(&turn);
    assert_eq!(join(review).unwrap().status, status::NEEDS_USER);
    manual.assert_worker_gets_the_message();
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_never_parked_still_delivers_a_message() {
    let manual = Manual::with(false, GATE);
    manual.harness.put(".gate", "");
    let review = manual.start_review();
    until("the reviewer runs", || {
        manual.harness.turn(&manual.reviewer()).is_some()
    });
    manual.message();
    assert_eq!(manual.row().status, status::REVIEWING);
    std::fs::remove_file(manual.harness.file(".gate")).unwrap();
    assert_eq!(join(review).unwrap().status, status::NEEDS_USER);
    manual.assert_worker_gets_the_message();
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_settled_verdict_still_delivers_a_message() {
    let mut manual = settled(Left::Verdict);
    manual.harness.reopen(Startup::Hold);
    manual.message();
    let conversation = &manual.harness.conversation;
    manual.harness.core.pause(conversation, false).unwrap();
    manual.assert_worker_gets_the_message();
    assert_eq!(manual.outcomes().len(), 1);
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_older_mail_leaves_the_verdict() {
    let manual = with_older_mail();
    let failed = manual.worker().unwrap().id;
    let response = join(manual.start_review()).unwrap();
    assert_eq!(response.status, status::NEEDS_USER);
    manual.assert_verdict_kept(&failed);
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_settled_verdict_ignores_older_mail() {
    let mut manual = settled_on(with_older_mail(), Left::Verdict);
    let failed = manual.worker().unwrap().id;
    restart(&mut manual, Startup::Resume);
    manual.assert_verdict_kept(&failed);
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_stale_queued_task_starts_after_the_review() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    let mut row = manual.row();
    row.status = status::QUEUED.into();
    manual.harness.core.store.update_task(&row).unwrap();
    let conversation = &manual.harness.conversation;
    let core = &manual.harness.core;
    core.maybe_continue_plan(conversation, &row.plan_id)
        .unwrap();
    manual.assert_no_worker();
    manual.wake(&turn);
    let error = join(review).unwrap_err().to_string();
    assert!(error.contains("discarded"), "{error}");
    until("the worker starts", || manual.worker().is_some());
    stop(&manual.harness);
}

#[test]
fn parked_manual_review_revision_waits_for_the_review() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    let revision = changed_goal(&manual);
    let core = manual.harness.core.clone();
    let conversation = manual.harness.conversation.clone();
    let revising = std::thread::spawn(move || {
        core.apply_user_revision(&conversation, "during-review", revision, false)
    });
    manual.assert_no_worker();
    assert!(!revising.is_finished());
    manual.assert_parked();
    manual.wake(&turn);
    join(review).unwrap();
    until("the revision applies", || revising.is_finished());
    assert_eq!(revising.join().unwrap().unwrap()["status"], "applied");
    assert_eq!(manual.row().input_generation, 1);
    stop(&manual.harness);
}

/// A revision that changes the reviewed task's goal.
fn changed_goal(manual: &Manual) -> PlanRevision {
    let store = &manual.harness.core.store;
    let mut spec: TaskContract = serde_json::from_value(manual.row().spec).unwrap();
    spec.goal = "Fix it another way".into();
    PlanRevision {
        plan: manual.task.plan_id.clone(),
        base_revision: store.plan_revision(&manual.task.plan_id).unwrap(),
        reason: "another way".into(),
        scope: None,
        tasks: vec![spec],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: vec![],
    }
}
