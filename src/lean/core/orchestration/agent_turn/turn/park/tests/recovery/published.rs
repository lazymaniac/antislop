//! Several paths continue a plan's last step after a restart. One of them
//! publishing the final audit must leave the others nothing to audit.

use super::super::super::super::recover::start_followups;
use super::*;
use crate::lean::core::open::resume_unfinished_final_audits;
use crate::lean::daemon::activation::resume_conversation;

fn auditing() -> Harness {
    let approve = r#"
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"#;
    Harness::with(ProviderKind::Claude, false, approve)
}

struct Unpublished {
    harness: Harness,
    turn: String,
    plan: String,
}

impl Unpublished {
    fn new() -> Self {
        let mut harness = auditing();
        let turn = harness.settled_audit();
        harness.fail_publication();
        harness.allow_publication();
        let plan = harness.accepted();
        Self {
            harness,
            turn,
            plan,
        }
    }

    fn publish(&self) {
        let harness = &self.harness;
        harness
            .core
            .maybe_continue_plan(&harness.conversation, &self.plan)
            .unwrap();
        harness.idle();
    }

    fn while_waiting(&self, path: impl FnOnce() + Send, meanwhile: impl FnOnce()) {
        let core = &self.harness.core;
        let starting = core.locks.turn(&self.harness.conversation, "plan-start");
        std::thread::scope(|threads| {
            let held = starting.lock().unwrap();
            threads.spawn(path);
            until("the start waits", || {
                !core.activity.operations.lock().unwrap().is_empty()
            });
            meanwhile();
            drop(held);
        });
        self.harness.idle();
    }

    fn published_while_waiting(&self, path: impl FnOnce() + Send) {
        self.while_waiting(path, || self.harness.report(&self.plan));
    }

    fn assert_reported_once(&self) {
        let harness = &self.harness;
        assert_eq!(harness.count("audit"), 1);
        assert_eq!(harness.count("plan_report_published"), 1);
        assert_eq!(harness.turns(AUDITOR), 1);
        let events = harness
            .core
            .store
            .events_since(&harness.conversation, 0, 500)
            .unwrap();
        let resumption = events
            .iter()
            .find(|event| event.payload.to_string().contains("could not resume"));
        assert!(resumption.is_none(), "{resumption:?}");
    }
}

impl Harness {
    fn accepted(&self) -> String {
        let plan = self.core.store.accepted_plan(&self.conversation);
        plan.unwrap().unwrap()
    }

    fn report(&self, plan: &str) {
        let store = &self.core.store;
        let audit = store.latest_audit_event(&self.conversation).unwrap();
        store
            .publish_plan_report(
                &self.conversation,
                plan,
                "report",
                audit.map(|event| event.seq),
            )
            .unwrap();
    }

    fn follow_up(&self, turn: &str) {
        let parked = self.core.store.parked_turn(turn).unwrap().unwrap();
        start_followups(&self.core, &parked, None, &AtomicBool::new(false)).unwrap();
    }

    fn requested_audit(&self, plan: &str) {
        let cancel = AtomicBool::new(false);
        self.core
            .plan_report(&self.conversation, plan, &cancel)
            .unwrap();
    }

    fn assert_no_result_kept(&self, plan: &str) {
        assert!(
            self.core
                .activity
                .recovered_results
                .lock()
                .unwrap()
                .is_empty()
        );
        assert_eq!(self.owed(), 0);
        let before = self.turns(AUDITOR);
        self.requested_audit(plan);
        assert_eq!(self.turns(AUDITOR), before + 1);
    }
}

#[test]
fn published_audit_is_not_repeated_by_followups_that_come_second() {
    let audit = Unpublished::new();
    audit.publish();
    audit.harness.follow_up(&audit.turn);
    audit.harness.idle();
    audit.assert_reported_once();
}

#[test]
fn published_audit_is_not_repeated_by_followups_that_wait_to_start() {
    let audit = Unpublished::new();
    audit.published_while_waiting(|| audit.harness.follow_up(&audit.turn));
    audit.assert_reported_once();
}

#[test]
fn published_audit_is_not_repeated_by_space() {
    let audit = Unpublished::new();
    let harness = &audit.harness;
    audit.published_while_waiting(|| {
        harness
            .core
            .resume_held_work(&harness.conversation)
            .unwrap();
    });
    audit.assert_reported_once();
}

#[test]
fn published_audit_is_not_repeated_by_the_daemon_start() {
    let audit = Unpublished::new();
    audit.published_while_waiting(|| {
        resume_unfinished_final_audits(&audit.harness.core).unwrap();
    });
    audit.assert_reported_once();
}

#[test]
fn published_audit_is_not_repeated_by_a_pending_activation() {
    let audit = Unpublished::new();
    let harness = &audit.harness;
    audit.published_while_waiting(|| {
        resume_conversation(&harness.core, &harness.conversation, Some(&audit.plan)).unwrap();
    });
    audit.assert_reported_once();
}

#[test]
fn published_audit_is_not_repeated_by_a_replayed_answer() {
    let audit = Unpublished::new();
    audit.publish();
    let harness = &audit.harness;
    harness.owe_answer();
    harness.core.resume_delivered_answer(&harness.conversation);
    until("the answer is replayed", || {
        !harness
            .core
            .delivered_answers_pending(&harness.conversation)
            .unwrap()
    });
    harness.idle();
    audit.assert_reported_once();
}

#[test]
fn published_report_keeps_no_result_of_a_park_that_waited_for_space() {
    let mut harness = auditing();
    harness.settled_audit();
    harness.reopen(Startup::Hold);
    let plan = harness.accepted();
    harness.report(&plan);
    harness.core.pause(&harness.conversation, false).unwrap();
    until("nothing is owed", || harness.owed() == 0);
    harness.idle();
    assert_eq!(harness.count("plan_report_published"), 1);
    assert_eq!(harness.turns(AUDITOR), 1);
    harness.assert_no_result_kept(&plan);
}

#[test]
fn published_report_drops_a_result_that_was_already_kept() {
    let harness = auditing();
    let turn = harness.settled_audit();
    let plan = harness.accepted();
    harness
        .core
        .activity
        .recovered_results
        .lock()
        .unwrap()
        .insert(
            (harness.conversation.clone(), AUDITOR.into()),
            RecoveredResult {
                plan: Some(plan.clone()),
                generation: None,
                answer: Some("kept".into()),
                cancel: Arc::new(AtomicBool::new(false)),
                turn: turn.clone(),
            },
        );
    harness.report(&plan);
    harness.follow_up(&turn);
    harness.idle();
    assert_eq!(harness.count("plan_report_published"), 1);
    harness.assert_no_result_kept(&plan);
}

#[test]
fn published_report_still_waits_for_a_task_approved_after_a_requested_audit() {
    let harness = auditing();
    let mut task = harness.accepted_task();
    let record = Parked {
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 0,
        },
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    settle_with(&harness, &turn, &json!({"type":"report","text":"done"}));
    task.status = "approved".into();
    harness.core.store.update_task(&task).unwrap();
    harness.requested_audit(&task.plan_id);
    for _ in 0..2 {
        harness.follow_up(&turn);
        harness.idle();
        assert_eq!(harness.count("plan_report_published"), 1);
        assert_eq!(harness.turns(AUDITOR), 2);
    }
}

#[test]
fn published_report_is_not_stopped_by_a_requested_audit() {
    let audit = Unpublished::new();
    let harness = &audit.harness;
    audit.while_waiting(
        || {
            harness
                .core
                .resume_held_work(&harness.conversation)
                .unwrap();
        },
        || harness.requested_audit(&audit.plan),
    );
    assert_eq!(harness.count("plan_report_published"), 1);
}

#[test]
fn published_recorded_audit_runs_no_auditor_after_hold_and_space() {
    let mut audit = Unpublished::new();
    audit.harness.reopen(Startup::Hold);
    let harness = &audit.harness;
    assert_eq!(harness.count("plan_report_published"), 0);
    harness.core.pause(&harness.conversation, false).unwrap();
    until("the report is published", || {
        harness.count("plan_report_published") == 1 && harness.owed() == 0
    });
    harness.idle();
    audit.assert_reported_once();
}

#[test]
fn published_plan_is_audited_again_after_a_revision() {
    let harness = auditing();
    let tasks = harness.task("kept");
    let plan = tasks[0].plan_id.clone();
    harness.accept(&plan);
    for mut task in tasks {
        task.status = "approved".into();
        harness.core.store.update_task(&task).unwrap();
    }
    let core = &harness.core;
    core.maybe_continue_plan(&harness.conversation, &plan)
        .unwrap();
    harness.idle();
    let mut reworded = core.store.plan(&plan).unwrap()[1].spec.clone();
    reworded["goal"] = json!("List more inputs");
    let revision = json!({"plan": plan, "reason": "the user's edit", "tasks": [reworded],
        "base_revision": core.store.plan_revision(&plan).unwrap(), "retire": []});
    let revision = serde_json::from_value(revision).unwrap();
    core.apply_user_revision(&harness.conversation, "reword", revision, false)
        .unwrap();
    until("the revised plan is reported", || {
        harness.count("plan_report_published") == 2
    });
    harness.idle();
    assert_eq!(harness.count("audit"), 2);
}
