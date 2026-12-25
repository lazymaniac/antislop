use super::*;

#[test]
fn a_reset_task_that_can_run_still_holds_the_session_and_continues() {
    let (fixture, tasks) = held_tasks(Team::NoQualityGates, &[spec("t1", "Inspect")], 1);
    let edited = json!([spec("t1", "Inspect only storage")]);
    revise(&fixture, &tasks[0].plan_id, edited, &[]).unwrap();
    force_stop(&fixture);
    let store = &fixture.core.store;
    store.set_paused(&fixture.conversation, false).unwrap();
    let told = notices(&fixture, HELD);
    let fixture = restart(fixture);
    assert!(fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(notices(&fixture, HELD), told + 1);
    finish(&fixture, &tasks[0].plan_id);
    assert_quiet_restart(fixture);
}

fn assert_unrunnable_edit_holds_nothing(specs: &[Value], edit: Value, edited: usize) {
    let (fixture, tasks) = held_tasks(Team::NoQualityGates, specs, 1);
    release(&fixture);
    revise(&fixture, &tasks[0].plan_id, json!([edit]), &[]).unwrap();
    let left = claims_of(&fixture, &tasks[edited]);
    assert!(left.is_empty(), "{left:?}");
    continue_session(&fixture);
    settled(&fixture);
    assert_quiet_restart(fixture);
}

fn deferred() -> Value {
    let mut deferred = spec("t1", "Inspect");
    deferred["deferred"] = json!(true);
    deferred
}

#[test]
fn a_deferred_reset_task_causes_no_hold() {
    assert_unrunnable_edit_holds_nothing(&[spec("t1", "Inspect")], deferred(), 0);
}

#[test]
fn a_reset_task_waiting_for_an_unapproved_dependency_causes_no_hold() {
    let mut waiting = spec("t2", "Measure");
    waiting["depends_on"] = json!(["t1"]);
    assert_unrunnable_edit_holds_nothing(&[deferred(), spec("t2", "Measure")], waiting, 1);
}

#[test]
fn an_invalidated_dependent_keeps_no_attempt_claim() {
    let fixture = fixture(Team::NoQualityGates);
    let mut dependent = spec("t2", "Measure");
    dependent["depends_on"] = json!(["t1"]);
    let tasks = planned(&fixture, &[spec("t1", "Inspect"), dependent]);
    let store = &fixture.core.store;
    let role = format!("worker:{}", tasks[1].id);
    let plan = Some(tasks[1].plan_id.as_str());
    store
        .start_turn(&fixture.conversation, &role, "codex", 0, plan)
        .unwrap();
    store.interrupt_running_turns().unwrap();
    let mut ran = tasks[1].clone();
    ran.status = "approved".into();
    ran.round = 1;
    store.update_task(&ran).unwrap();
    assert!(!claims_of(&fixture, &tasks[1]).is_empty());
    store
        .invalidate_task_dependents(&fixture.conversation, &tasks[0])
        .unwrap();
    let left = claims_of(&fixture, &tasks[1]);
    assert!(left.is_empty(), "{left:?}");
}

fn assert_cancelled_start_rolls_back(fixture: &Fixture) {
    let new = planned(fixture, &[spec("t3", "Replace")]);
    let (conversation, plan) = (&fixture.conversation, &new[0].plan_id);
    let started = fixture
        .core
        .start_plan(conversation, plan, |store, cancel| {
            cancel.store(true, Ordering::SeqCst);
            store.queue_plan_cancellable(conversation, plan, cancel)
        });
    assert!(started.unwrap_err().to_string().contains("cancelled"));
}

#[test]
fn a_rolled_back_start_or_revision_keeps_the_old_claims() {
    let (fixture, tasks) = held_tasks(Team::NoQualityGates, &two_tasks(), 2);
    let held = claims(&fixture);
    assert_cancelled_start_rolls_back(&fixture);
    assert_eq!(claims(&fixture), held);

    fixture
        .core
        .store
        .db()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON events WHEN NEW.kind='graph_updated'
             BEGIN SELECT RAISE(ABORT,'revision refused'); END",
        )
        .unwrap();
    let refused = revise(&fixture, &tasks[0].plan_id, json!([]), &["t2"]);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("revision refused")
    );
    assert_eq!(claims(&fixture), held);
}

fn held_request(role: &str) -> Fixture {
    stop_in_review(fixture(Team::NoQualityGates), |fixture| {
        let store = &fixture.core.store;
        start_planned(fixture, &[spec("t1", "Inspect")]);
        record_worker_sessions(fixture, 1);
        let asked = store
            .add_message(&fixture.conversation, "user", "what next?")
            .unwrap();
        store
            .start_turn(&fixture.conversation, role, "codex", asked.seq, None)
            .unwrap();
        None
    })
}

fn held_origin(fixture: &Fixture, role: &str) -> Option<String> {
    pending_claims(fixture)
        .into_iter()
        .find(|claim| claim.role.as_deref() == Some(role))
        .and_then(|claim| claim.origin_turn_id)
}

fn successors_of(fixture: &Fixture, origin: &str) -> i64 {
    fixture
        .core
        .store
        .db()
        .query_row(
            "SELECT COUNT(*) FROM turns WHERE recovery_origin=?1",
            [origin],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn an_interrupted_orchestration_request_survives_a_replaced_plan() {
    for role in ["orchestrator", "planner"] {
        let fixture = held_request(role);
        let origin = held_origin(&fixture, role).unwrap();
        let new = start_planned(&fixture, &[spec("t3", "Replace")]);
        assert_eq!(held_origin(&fixture, role).as_ref(), Some(&origin));
        finish(&fixture, &new[0].plan_id);
        assert_eq!(held_origin(&fixture, role), None);
        assert_eq!(successors_of(&fixture, &origin), 1);
    }
}
