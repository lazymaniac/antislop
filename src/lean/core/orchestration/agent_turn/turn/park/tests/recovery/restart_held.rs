//! A session held for other work: its parked turn still wakes, a reply shows
//! at once, and whatever could start an agent waits for the continue.

use super::*;

impl Harness {
    fn assert_held_for_a_park(&self) {
        assert!(self.held());
        assert_eq!(self.hold_notes(), (1, 1));
    }

    /// The woken turn settled and nothing of its result is owed any more.
    fn applied(&self, turn: &str) {
        self.receipt(turn);
        until("the result is applied", || self.owed() == 0);
    }

    /// Ends the parked turn with `result`, which its CLI had already sent.
    fn submitted(&self, record: &Parked, result: Value) -> String {
        let turn = self.fabricate(record);
        self.core
            .store
            .db()
            .execute(
                "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                [&turn, &result.to_string()],
            )
            .unwrap();
        turn
    }

    fn planning(&self) -> u64 {
        let store = &self.core.store;
        store
            .interview_summary(&self.conversation, "summary", 0)
            .unwrap();
        store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
                [&self.conversation],
            )
            .unwrap();
        store
            .select_team(&self.conversation, Team::NoQualityGates, "Report only")
            .unwrap();
        self.asked("plan this")
    }
}

/// An accepted task cut off mid-run and mail for the plan reviewer.
fn other_work(harness: &Harness) -> store::Task {
    let mut task = harness.accepted_task();
    task.status = "working".into();
    harness.core.store.update_task(&task).unwrap();
    let role = format!("worker:{}", task.id);
    harness.running(&parked(&role), Some(&task.plan_id));
    harness.queue_mail(PLAN_REVIEWER);
    task
}

#[test]
fn parked_restart_held_without_a_park_keeps_the_notice_text() {
    let mut harness = Harness::new(ProviderKind::Claude);
    harness.queue_mail(PLAN_REVIEWER);
    harness.restart(POLL);
    assert!(harness.held());
    let events = harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap();
    let notice = events.iter().find(|event| event.kind == "notice").unwrap();
    assert_eq!(
        notice.payload["text"],
        "the daemon restarted while this session had work in progress; the session is \
         paused so you can change the configuration first. Continue the session to resume \
         the interrupted work"
    );
}

#[test]
fn parked_restart_held_shows_the_reply_and_starts_the_rest_on_continue() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let task = other_work(&harness);
    let record = Parked {
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.fabricate(&record);
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.pass_grace(&record);
    harness.applied(&turn);
    assert_eq!(harness.said(ORCHESTRATOR), ["double answer"]);
    assert_eq!(harness.prompts(), [(turn, true)]);
    std::thread::sleep(Duration::from_millis(700));
    let worker = format!("worker:{}", task.id);
    assert!(harness.held());
    let started = |harness: &Harness| (harness.turns(&worker), harness.turns(PLAN_REVIEWER));
    assert_eq!(
        (started(&harness), harness.turns(ORCHESTRATOR)),
        ((1, 0), 1)
    );
    harness.core.pause(&harness.conversation, false).unwrap();
    until("the reviewer runs", || harness.turns(PLAN_REVIEWER) == 1);
    harness.until_approved(std::slice::from_ref(&task));
    assert_eq!(started(&harness), (2, 1));
    assert_eq!(harness.turns(&format!("reviewer:{}", task.id)), 1);
}

#[test]
fn parked_restart_held_reminds_the_woken_turn_of_its_result() {
    let mut harness = Harness::new(ProviderKind::Opencode);
    harness.put(".wait_for_reminder", "");
    harness.queue_mail(PLAN_REVIEWER);
    let record = Parked {
        provider: ProviderKind::Opencode,
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.fabricate(&record);
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.pass_grace(&record);
    harness.applied(&turn);
    assert_eq!(harness.lines(".reminders").len(), 1);
    assert!(harness.held());
}

#[test]
fn parked_restart_held_keeps_planning_for_the_continue() {
    let mut harness = Harness::new(ProviderKind::Claude);
    harness.running(&parked(COMMENT_ORCHESTRATOR), None);
    let record = Parked {
        upto_message: harness.asked("how far are you?"),
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.submitted(&record, json!({"type":"report","text":"not started"}));
    harness.planning();
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.applied(&turn);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(harness.said(ORCHESTRATOR), ["not started"]);
    assert_eq!(harness.turns(PLANNER), 0);
    harness.core.pause(&harness.conversation, false).unwrap();
    until("the planner starts", || harness.turns(PLANNER) == 1);
    harness.core.cancel(&harness.conversation);
    harness.idle();
    assert_eq!(harness.turns(PLANNER), 1);
}

#[test]
fn parked_restart_held_keeps_a_worker_result_for_the_continue() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let worker = harness.parked_worker(&[analysis("other", &[])]);
    let [producer, dependent, other] = &worker.tasks[..] else {
        panic!("three tasks")
    };
    let mut cut_off = other.clone();
    cut_off.status = "working".into();
    harness.core.store.update_task(&cut_off).unwrap();
    let other_role = format!("worker:{}", other.id);
    harness.running(&parked(&other_role), Some(&other.plan_id));
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.pass_grace(&worker.record);
    harness.receipt(&worker.turn);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(harness.owed(), 1);
    assert_ne!(harness.task_status(producer), "approved");
    assert_eq!(harness.turns(&format!("reviewer:{}", producer.id)), 0);
    assert_eq!(harness.turns(&format!("worker:{}", dependent.id)), 0);
    assert_eq!(harness.turns(&other_role), 1);
    harness.core.pause(&harness.conversation, false).unwrap();
    harness.until_approved(&worker.tasks);
    assert_eq!(harness.turns(&worker.record.role), 1);
    assert_eq!(harness.turns(&format!("reviewer:{}", producer.id)), 1);
    assert_eq!(harness.turns(&format!("worker:{}", dependent.id)), 1);
    assert_eq!(harness.turns(&other_role), 2);
}

#[test]
fn parked_restart_held_answers_a_message_sent_after_the_restart() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let mail = harness.queue_mail(ORCHESTRATOR);
    let record = Parked {
        inbox: vec![mail],
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    harness.fabricate(&record);
    harness.queue_mail(ORCHESTRATOR);
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness
        .core
        .send(&harness.conversation, "and this too")
        .unwrap();
    assert_eq!(harness.turns(ORCHESTRATOR), 1);
    harness.pass_grace(&record);
    until("both are answered", || {
        harness.said(ORCHESTRATOR).len() == 2
    });
    harness.idle();
    assert!(harness.held());
    assert_eq!(harness.turns(ORCHESTRATOR), 2);
}

#[test]
fn parked_restart_held_stores_a_planner_reply_at_once() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.planning(),
        continuation: Continuation::Planning,
        ..parked(PLANNER)
    };
    harness.queue_mail(PLAN_REVIEWER);
    let turn = harness.submitted(&record, json!({"type":"report","text":"a planner reply"}));
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.applied(&turn);
    assert_eq!(harness.said(PLANNER), ["a planner reply"]);
    assert!(harness.held());
    harness.idle();
}

#[test]
fn parked_restart_held_reviews_a_submitted_plan_only_after_the_continue() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.planning(),
        continuation: Continuation::Planning,
        ..parked(PLANNER)
    };
    harness.queue_mail(ORCHESTRATOR);
    let plan = json!({"type":"plan","document":"# Kept plan","tasks":[analysis("only", &[])]});
    let turn = harness.submitted(&record, plan);
    harness.restart(POLL);
    harness.assert_held_for_a_park();
    harness.receipt(&turn);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!((harness.owed(), harness.count("plan_review")), (1, 0));
    assert!(harness.said(PLANNER_DRAFT).is_empty());
    harness.core.pause(&harness.conversation, false).unwrap();
    until("the plan is proposed", || harness.owed() == 0);
    harness.idle();
    assert_eq!(harness.said(PLANNER_DRAFT), ["# Kept plan"]);
    assert_eq!(harness.turns(PLAN_REVIEWER), 1);
}
