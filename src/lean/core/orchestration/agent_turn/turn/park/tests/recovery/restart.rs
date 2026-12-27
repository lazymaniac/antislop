//! A daemon restart, which holds interrupted work: parked turns wake by
//! themselves, and only the user's pause or cancel keeps them from it.

use super::*;
use crate::lean::store::TurnStatus;
use serde_json::Value;

#[path = "restart_held.rs"]
mod held;

const GRACE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_secs(60);

/// A parked worker of an accepted plan, with mail in its inbox.
struct Worker {
    record: Parked,
    turn: String,
    tasks: Vec<store::Task>,
}

fn analysis(id: &str, depends_on: &[&str]) -> Value {
    json!({"id":id,"title":id,"goal":"List inputs","kind":"analysis","change_kind":"none",
        "depends_on":depends_on,"acceptance_criteria":[{"id":"C1","text":"Done"}]})
}

impl Harness {
    /// Reopens as the daemon does, with a grace a test can stand inside.
    fn restart(&mut self, poll: Duration) {
        self.reopen(Startup::Hold);
        *self.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(GRACE, poll));
    }

    fn held(&self) -> bool {
        self.core.store.paused(&self.conversation).unwrap()
    }

    pub(super) fn turns(&self, role: &str) -> i64 {
        self.core
            .store
            .db()
            .query_row(
                "SELECT count(*) FROM turns WHERE conversation_id=?1 AND role=?2",
                [self.conversation.as_str(), role],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn task_status(&self, task: &store::Task) -> String {
        self.core
            .store
            .task_by_id(&task.id)
            .unwrap()
            .unwrap()
            .status
    }

    /// Moves the clock just past the reset plus grace of `record`.
    fn pass_grace(&self, record: &Parked) {
        self.advance_to(record.reset_at_ms.unwrap() + GRACE.as_millis() as i64 + 200);
    }

    fn wake_after_grace(&self, turn: &str, record: &Parked) {
        self.advance_to(record.reset_at_ms.unwrap() + GRACE.as_millis() as i64 - 5_000);
        self.assert_still_parked(turn);
        self.pass_grace(record);
        self.receipt(turn);
        assert_eq!(self.turn_status(turn), TurnStatus::Done);
        self.delivery(record);
    }

    /// Delivery is stored after the receipt, in its own transaction.
    fn delivery(&self, record: &Parked) {
        until("the woken turn's mail is delivered", || {
            let store = &self.core.store;
            let pending = store.pending_mail(&self.conversation, &record.role);
            pending.unwrap().is_empty()
        });
    }

    fn receipt(&self, turn: &str) {
        until("the woken turn settles", || {
            self.core.store.park_receipt(turn).unwrap().is_some()
        });
    }

    /// The restart notices, and how many say a parked turn wakes by itself.
    fn hold_notes(&self) -> (usize, usize) {
        let events = self
            .core
            .store
            .events_since(&self.conversation, 0, 500)
            .unwrap();
        let notices = events
            .iter()
            .map(|event| event.payload.to_string())
            .filter(|text| text.contains("the daemon restarted"))
            .collect::<Vec<_>>();
        let parked = notices
            .iter()
            .filter(|text| text.contains("wakes by itself"))
            .count();
        (notices.len(), parked)
    }

    fn assert_not_held(&self) {
        assert!(!self.held());
        assert_eq!((self.count("paused"), self.hold_notes().0), (0, 0));
    }

    /// The parked turn resumed its own session once and took its mail.
    fn assert_resumed(&self, role: &str, turn: &str, delivered: usize) {
        assert_eq!(self.prompts()[0], (turn.to_owned(), true));
        assert_eq!(self.turns(role), 1);
        let resumed = self.turn(role).unwrap();
        assert_eq!(resumed.session_id.as_deref(), Some("original-session"));
        assert_eq!(self.count("mail_delivered"), delivered);
        let pending = self.core.store.pending_mail(&self.conversation, role);
        assert!(pending.unwrap().is_empty());
    }

    /// An accepted plan: `producer`, parked mid-round, its `dependent`, and
    /// `more` tasks.
    fn parked_worker(&self, more: &[Value]) -> Worker {
        let mut specs = vec![
            analysis("producer", &[]),
            analysis("dependent", &["producer"]),
        ];
        specs.extend_from_slice(more);
        let store = &self.core.store;
        let tasks = store.add_plan(&self.conversation, &specs).unwrap();
        self.accept(&tasks[0].plan_id);
        let record = self.worker_record(&tasks[0]);
        let turn = self.running(&record, Some(&tasks[0].plan_id));
        self.park_record(&record, &turn, None);
        Worker {
            record,
            turn,
            tasks,
        }
    }

    fn worker_record(&self, task: &store::Task) -> Parked {
        let mut task = task.clone();
        task.status = "working".into();
        task.round = 1;
        self.core.store.update_task(&task).unwrap();
        let role = format!("worker:{}", task.id);
        Parked {
            inbox: vec![self.queue_mail(&role)],
            continuation: Continuation::TaskWorker {
                task: task.id.clone(),
                round: 1,
            },
            policy: ParkPolicy::TaskRound {
                task: task.id.clone(),
                round: 1,
            },
            ..parked(&role)
        }
    }

    fn until_approved(&self, tasks: &[store::Task]) {
        until("the tasks are approved", || {
            tasks
                .iter()
                .all(|task| self.task_status(task) == "approved")
        });
        self.core.cancel(&self.conversation);
        until("the plan ends", || !self.core.busy());
    }
}

#[test]
fn parked_restart_wake_of_an_orchestrator_needs_no_continue() {
    for owns_mail in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let mail = owns_mail.then(|| harness.queue_mail(ORCHESTRATOR));
        let record = Parked {
            inbox: mail.into_iter().collect(),
            ..parked(ORCHESTRATOR)
        };
        let turn = harness.fabricate(&record);
        harness.restart(POLL);
        harness.assert_not_held();
        harness.wake_after_grace(&turn, &record);
        harness.assert_resumed(ORCHESTRATOR, &turn, usize::from(owns_mail));
        assert_eq!(harness.count("turn_finished"), 1);
        assert_eq!(harness.prompts().len(), 1);
    }
}

#[test]
fn parked_restart_wake_polls_when_the_reset_is_unknown() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        reset_at_ms: None,
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.fabricate(&record);
    harness.restart(Duration::from_secs(3));
    harness.assert_not_held();
    harness.assert_still_parked(&turn);
    assert_eq!(harness.settled(&turn), TurnStatus::Done);
    harness.assert_resumed(ORCHESTRATOR, &turn, 0);
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn parked_restart_wake_of_a_worker_starts_its_dependent() {
    for already_woken in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let worker = harness.parked_worker(&[]);
        if already_woken {
            harness.core.store.claim_parked(&worker.turn).unwrap();
        }
        harness.restart(POLL);
        harness.assert_not_held();
        harness.wake_after_grace(&worker.turn, &worker.record);
        harness.until_approved(&worker.tasks);
        harness.assert_resumed(&worker.record.role, &worker.turn, 1);
        let dependent = format!("worker:{}", worker.tasks[1].id);
        assert_eq!(harness.turns(&dependent), 1);
        assert!(!harness.held());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Paused {
    BeforeRestart,
    AfterRestart,
    OnHeldSession,
}

#[test]
fn parked_restart_pause_by_the_user_suppresses_the_wake() {
    for when in [
        Paused::BeforeRestart,
        Paused::AfterRestart,
        Paused::OnHeldSession,
    ] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let record = parked(ORCHESTRATOR);
        let turn = harness.fabricate(&record);
        if when == Paused::OnHeldSession {
            harness.queue_mail(PLAN_REVIEWER);
        }
        if when == Paused::BeforeRestart {
            harness.core.pause(&harness.conversation, true).unwrap();
        }
        harness.restart(POLL);
        assert_eq!(harness.held(), when != Paused::AfterRestart);
        if when != Paused::BeforeRestart {
            harness.core.pause(&harness.conversation, true).unwrap();
        }
        harness.pass_grace(&record);
        harness.assert_still_parked(&turn);
        harness.core.pause(&harness.conversation, false).unwrap();
        harness.receipt(&turn);
        assert!(harness.prompts().contains(&(turn.clone(), true)));
        harness.core.cancel(&harness.conversation);
        harness.idle();
    }
}

#[test]
fn parked_restart_pause_leaves_cancel_to_end_the_wait() {
    for held in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let turn = harness.fabricate(&parked(ORCHESTRATOR));
        if held {
            harness.queue_mail(PLAN_REVIEWER);
        }
        harness.restart(POLL);
        assert_eq!(harness.held(), held);
        harness.core.cancel(&harness.conversation);
        assert_eq!(harness.settled(&turn), TurnStatus::Cancelled);
        assert!(harness.prompts().is_empty());
        assert_eq!(harness.count("turn_waking"), 0);
    }
}
