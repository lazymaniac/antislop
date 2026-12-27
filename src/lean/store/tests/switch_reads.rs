use super::provider_blocks::{Fixture, fixture, quota, request};
use crate::lean::store::PlansPage;
use crate::lean::store::provider_blocks::{ANOTHER_PROFILE_RAN_SINCE, SWITCH_READS, SwitchOutcome};
use serde_json::{json, to_value};

fn ran(fixture: &Fixture, conversation: &str, role: &str, session: &str, profile: &str) {
    let turn = fixture.turn_in(conversation, role, None);
    fixture.store.set_session(&turn.id, session).unwrap();
    queued(fixture, conversation, &turn.id, profile);
}

fn queued(fixture: &Fixture, conversation: &str, turn: &str, profile: &str) {
    let payload = json!({"profile": profile});
    fixture
        .store
        .append_event(conversation, Some(turn), None, "turn_queued", &payload)
        .unwrap();
}

#[test]
fn only_a_later_turn_of_another_profile_counts_as_having_run_since() {
    let fixture = fixture();
    let here = fixture.conversation.clone();
    let other = fixture.other_conversation();
    let since = |session: &str, profile: &str| {
        fixture
            .store
            .another_profile_ran_since(&here, "orchestrator", session, profile)
            .unwrap()
    };
    ran(&fixture, &here, "orchestrator", "older", "backup");
    ran(&fixture, &here, "orchestrator", "kept", "primary");
    ran(&fixture, &other, "orchestrator", "kept", "backup");
    ran(&fixture, &here, "planner", "kept", "backup");
    assert!(!since("kept", "primary"));

    ran(&fixture, &here, "orchestrator", "next", "primary");
    ran(&fixture, &other, "orchestrator", "next", "backup");
    assert!(!since("kept", "primary"));
    assert!(since("kept", "backup"));
    assert!(!since("unknown", "primary"));

    ran(&fixture, &here, "orchestrator", "last", "backup");
    assert!(since("kept", "primary"));
    assert!(since("kept", "backup"));
    assert!(!since("last", "backup"));
}

#[test]
fn a_turn_that_started_no_cli_has_not_run_since() {
    let fixture = fixture();
    let here = fixture.conversation.clone();
    let since = || {
        fixture
            .store
            .another_profile_ran_since(&here, "orchestrator", "kept", "backup")
            .unwrap()
    };
    ran(&fixture, &here, "orchestrator", "kept", "backup");
    let passed = fixture.turn_in(&here, "orchestrator", None);
    queued(&fixture, &here, &passed.id, "primary");
    let block = quota();
    let mut unlaunched = request(&passed, &block);
    unlaunched.launched = false;
    let SwitchOutcome::Switched(successor) = fixture.store.switch_turn(unlaunched).unwrap() else {
        panic!("expected a switch");
    };
    queued(&fixture, &here, &successor.id, "other");
    assert!(!since());

    fixture
        .store
        .append_event(&here, Some(&successor.id), None, "turn_started", &json!({}))
        .unwrap();
    assert!(since());
}

#[test]
fn the_runtime_store_searches_queued_events_by_conversation_and_turn() {
    let fixture = fixture();
    let plan = fixture.query_plan(
        ANOTHER_PROFILE_RAN_SINCE,
        ["c", "role", "session", "profile"],
    );
    let events: Vec<_> = plan
        .iter()
        .filter(|step| step.split_whitespace().nth(1) == Some("e"))
        .collect();
    assert_eq!(
        events,
        ["SEARCH e USING INDEX events_by_session (conversation_id=? AND turn_id=?)"],
        "{plan:#?}"
    );
}

fn switched_plan(fixture: &Fixture, name: &str) -> (String, String, String) {
    let task = fixture.task();
    let blocked = fixture.turn(&format!("worker:{}", task.id), Some(&task.plan_id));
    let block = quota();
    let (from, to) = (format!("from-{name}"), format!("to-{name}"));
    let mut request = request(&blocked, &block);
    (request.from_profile, request.to_profile) = (&from, &to);
    let SwitchOutcome::Switched(successor) = fixture.store.switch_turn(request).unwrap() else {
        panic!("expected a switch");
    };
    (task.plan_id, blocked.id, successor.id)
}

#[test]
fn a_page_reads_the_switched_turns_once_and_names_every_plan() {
    let fixture = fixture();
    let names = ["first", "second", "third"];
    let plans = names.map(|name| switched_plan(&fixture, name));
    SWITCH_READS.set(0);
    let page = fixture
        .store
        .plans_page(&fixture.conversation, 0, 50)
        .unwrap();
    assert_eq!(SWITCH_READS.get(), 1);
    assert_eq!(page.plans.len(), plans.len());

    for (name, plan) in names.iter().zip(&plans) {
        assert_names_its_profiles(&fixture, &page, name, plan);
    }
}

fn assert_names_its_profiles(
    fixture: &Fixture,
    page: &PlansPage,
    name: &str,
    (plan, blocked, successor): &(String, String, String),
) {
    let history = page.plans.iter().find(|found| found.id == *plan).unwrap();
    let turns: Vec<_> = history
        .turns
        .iter()
        .map(|turn| {
            let profile = turn.profile.clone();
            (turn.turn_id.clone(), profile, turn.switched_to.clone())
        })
        .collect();
    let from = Some(format!("from-{name}"));
    let to = Some(format!("to-{name}"));
    let expected = [
        (blocked.clone(), from, Some(successor.clone())),
        (successor.clone(), to.clone(), None),
    ];
    assert_eq!(turns, expected);
    assert_eq!(history.agents[0].profile, to);
    let alone = fixture.store.plan_history(&fixture.conversation, plan);
    assert_eq!(
        to_value(history).unwrap(),
        to_value(alone.unwrap()).unwrap()
    );
}
