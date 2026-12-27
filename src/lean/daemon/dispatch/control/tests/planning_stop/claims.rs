use super::super::recovery_gaps::pending;
use super::super::review_resume::notices;
use super::super::review_resume::superseded::{HELD, assert_quiet_restart};
use super::*;
use crate::lean::TurnStatus;
use crate::lean::native::reset_time::ParkTiming;
use crate::lean::turn_result::TurnResult;

fn turns(fixture: &Fixture) -> i64 {
    let db = fixture.core.store.db();
    db.query_row("SELECT COUNT(*) FROM turns", [], |row| row.get(0))
        .unwrap()
}

fn running_roles(fixture: &Fixture) -> Vec<String> {
    let db = fixture.core.store.db();
    let query = "SELECT role FROM turns WHERE status='running' ORDER BY role";
    let mut statement = db.prepare(query).unwrap();
    let roles = statement.query_map([], |row| row.get(0)).unwrap();
    roles.collect::<std::result::Result<_, _>>().unwrap()
}

/// Restarts the stopped core and checks that it holds the session with one
/// notice and asks no agent.
fn held(fixture: Fixture) -> Fixture {
    let ran = turns(&fixture);
    let fixture = restart(fixture);
    assert!(fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(notices(&fixture, HELD), 1);
    assert!(!fixture.core.busy());
    assert_eq!(turns(&fixture), ran);
    fixture
}

#[test]
fn a_cut_off_runtime_consultation_holds_once_and_leaves_no_claim() {
    let fixture = consulting("architecture", false);
    force_stop(&fixture);
    settled(&fixture);
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
    let fixture = held(fixture);
    continued(&fixture);
    assert_quiet_restart(fixture);
}

#[test]
fn a_cut_off_planner_consultation_holds_through_the_planners_claim_only() {
    let fixture = consulting("ui_design", true);
    force_stop(&fixture);
    settled(&fixture);
    let fixture = held(fixture);
    let planners = ("turn".to_owned(), Some(PLANNER.to_owned()));
    assert_eq!(pending(&fixture), [planners]);
    continued(&fixture);
    assert_quiet_restart(fixture);
}

#[test]
fn a_cut_off_advisory_consultation_of_a_proposed_plan_holds_nothing() {
    let fixture = fixture_consulting("ui_design", &[".consult", ".advisory"]);
    wait_for("the plan was not proposed beside the consultation", || {
        !events(&fixture, "plan_proposed").is_empty()
            && running_roles(&fixture)
                .iter()
                .all(|role| role.starts_with("planning-ui_design:"))
    });
    assert_eq!(running_roles(&fixture).len(), 1);
    force_stop(&fixture);
    settled(&fixture);
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
    let fixture = restart(fixture);
    assert!(!fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(notices(&fixture, HELD), 0);
}

#[test]
fn a_request_no_agent_was_asked_is_held_by_the_next_start() {
    let fixture = fixture(Team::Feature);
    write_planner_cli(&fixture);
    confirm_interview(&fixture);
    force_stop(&fixture);
    let fixture = held(fixture);
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
    continued(&fixture);
}

#[test]
fn a_stop_between_two_consultations_is_held_by_the_next_start() {
    let fixture = consulting("analysis", false);
    std::fs::write(fixture.core.state.join("stopped"), []).unwrap();
    std::fs::remove_file(beside_cli(&fixture, ".hold_consultation")).unwrap();
    settled(&fixture);
    assert_eq!(lines(&fixture, ".consultations"), ["analysis"]);
    assert!(running_roles(&fixture).is_empty());
    force_stop(&fixture);
    let fixture = held(fixture);
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
    continued(&fixture);
    assert_eq!(
        lines(&fixture, ".consultations"),
        ["analysis", "architecture"]
    );
}

#[test]
fn an_unreadable_conversation_does_not_prevent_the_start() {
    let fixture = fixture(Team::Feature);
    confirm_interview(&fixture);
    let unreadable = "UPDATE messages SET author=x'00'";
    fixture.core.store.db().execute(unreadable, []).unwrap();
    force_stop(&fixture);
    let fixture = restart(fixture);
    assert!(notices(&fixture, "could not restore conversation") > 0);
    assert_eq!(notices(&fixture, HELD), 0);
}

#[test]
fn what_a_stopped_consultation_delivers_late_is_rejected() {
    let fixture = consulting("architecture", false);
    let store = &fixture.core.store;
    let query = "SELECT id FROM turns WHERE status='running'";
    let turn: String = store.db().query_row(query, [], |row| row.get(0)).unwrap();
    force_stop(&fixture);
    settled(&fixture);
    let late: TurnResult = serde_json::from_value(json!({"type":"report","text":"late"})).unwrap();
    assert!(store.save_turn_result(&turn, &late).is_err());
    store.finish_turn(&turn, TurnStatus::Done, None).unwrap();
    let status: String = store
        .db()
        .query_row("SELECT status FROM turns WHERE id=?1", [&turn], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(status, "interrupted");
}

#[test]
fn a_resumed_planner_request_whose_preparation_fails_is_not_asked_again() {
    let fixture = fixture(Team::Feature);
    confirm_interview(&fixture);
    let store = &fixture.core.store;
    let asked = store.messages_after(&fixture.conversation, 0).unwrap();
    let upto = asked.last().unwrap().seq;
    store
        .start_turn(&fixture.conversation, PLANNER, "codex", upto, None)
        .unwrap();
    force_stop(&fixture);
    let fixture = restart(fixture);
    std::fs::remove_file(beside_cli(&fixture, "")).unwrap();
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(failed_planner_turns(&fixture), 1);
    assert_eq!(blockers(&fixture).len(), 1);
    assert!(pending(&fixture).is_empty(), "{:?}", pending(&fixture));
}

#[test]
fn a_request_waiting_for_a_parked_consultation_holds_nothing() {
    let fixture = fixture(Team::Feature);
    write_planner_cli(&fixture);
    let limit = "You've hit your usage limit\n";
    std::fs::write(beside_cli(&fixture, ".refusal"), limit).unwrap();
    std::fs::write(beside_cli(&fixture, ".refuse_times"), "1000000").unwrap();
    let probe = Duration::from_millis(200);
    *fixture.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(probe, probe));
    confirm_interview(&fixture);
    fixture.core.wake(&fixture.conversation);
    wait_for("the consultation was not parked", || {
        let parks = fixture.core.store.unsettled_parks(None, None, None);
        !parks.unwrap().is_empty()
    });
    force_stop(&fixture);
    let fixture = restart(fixture);
    assert!(!fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(notices(&fixture, HELD), 0);
}
