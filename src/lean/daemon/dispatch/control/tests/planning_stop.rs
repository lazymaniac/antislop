use super::review_resume::{confirm_interview, continue_session, events, restart, root, settled};
use super::*;
use crate::lean::{PLANNER, PLANNER_BLOCKER};

mod claims;

/// Plans one inspection task and approves it in review. With `.consult` next to
/// it, the planner first asks the architect again. The first such question is
/// held.
const PLANNER_CLI: &str = r###"#!/usr/bin/env python3
import json, os, sys, time, urllib.request


def tool(name, **arguments):
    arguments["turn"] = os.environ["FIXTURE_TURN"]
    params = {"name": name, "arguments": arguments}
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})
    headers = {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}
    request = urllib.request.Request(os.environ["ANTISLOP_MCP_URL"], body.encode(), headers)
    reply = json.load(urllib.request.urlopen(request, timeout=30))["result"]
    if reply.get("isError"):
        raise SystemExit(reply["content"][0]["text"])
    return json.loads(reply["content"][0]["text"])


def consult():
    if not os.path.exists(__file__ + ".asked"):
        open(__file__ + ".asked", "w").close()
        with open(__file__ + ".hold_consultation", "w") as hold:
            hold.write("architecture")
    question = "Which order of changes fits?"
    result = tool("consult_planning", kind="architecture", question=question, refresh=True)
    while result["state"] == "running":
        time.sleep(0.02)
        result = tool("read_planning_result", reference=result["reference"])


if os.path.exists(__file__ + ".consult") and "Planning findings consumed" in sys.argv[-1]:
    consult()
task = {"id": "t1", "title": "T", "goal": "Inspect", "kind": "analysis", "change_kind": "none",
        "acceptance_criteria": [{"id": "C1", "text": "ok"}]}
answer = "# Plan\nInspect.\n```plan\n%s\n```\n```verdict\n%s\n```" % (
    json.dumps({"tasks": [task]}), json.dumps({"approved": True, "findings": []}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
"###;

fn beside_cli(fixture: &Fixture, suffix: &str) -> PathBuf {
    root(fixture).join(format!("fake-codex{suffix}"))
}

fn lines(fixture: &Fixture, suffix: &str) -> Vec<String> {
    std::fs::read_to_string(beside_cli(fixture, suffix))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn write_planner_cli(fixture: &Fixture) {
    let script = beside_cli(fixture, "");
    std::fs::write(&script, PLANNER_CLI).unwrap();
    interactive(&script);
}

/// Starts planning and returns while the last of the consultations `asked` runs.
fn start_consulting(fixture: &Fixture, asked: &[&str]) {
    confirm_interview(fixture);
    fixture.core.wake(&fixture.conversation);
    wait_for("the consultation did not start", || {
        lines(fixture, ".consultations") == asked
    });
}

/// Holds the consultation of `kind` that prepares the planner's turn.
fn consulting(kind: &str) -> Fixture {
    let fixture = fixture(AgentSet::default());
    write_planner_cli(&fixture);
    std::fs::write(beside_cli(&fixture, ".hold_consultation"), kind).unwrap();
    let prepared = ["analysis", "architecture"];
    let asked = prepared.iter().position(|prepared| *prepared == kind);
    start_consulting(&fixture, &prepared[..=asked.unwrap()]);
    fixture
}

/// Holds a consultation that the planner asked for itself.
fn planner_consulting() -> Fixture {
    let fixture = fixture(AgentSet::default());
    write_planner_cli(&fixture);
    std::fs::write(beside_cli(&fixture, ".consult"), "").unwrap();
    start_consulting(&fixture, &["analysis", "architecture", "architecture"]);
    fixture
}

fn blockers(fixture: &Fixture) -> Vec<String> {
    let messages = fixture.core.store.messages_after(&fixture.conversation, 0);
    messages
        .unwrap()
        .into_iter()
        .filter(|message| message.author == PLANNER_BLOCKER)
        .map(|message| message.text)
        .collect()
}

fn failed_planner_turns(fixture: &Fixture) -> i64 {
    let query = "SELECT COUNT(*) FROM turns WHERE role=?1 AND status='failed'";
    let db = fixture.core.store.db();
    db.query_row(query, [PLANNER], |row| row.get(0)).unwrap()
}

/// Presses Space, lets consultations finish and waits for the proposed plan.
fn continued(fixture: &Fixture) {
    let _ = std::fs::remove_file(beside_cli(fixture, ".hold_consultation"));
    continue_session(fixture);
    wait_for("no plan was proposed", || {
        !events(fixture, "plan_proposed").is_empty()
    });
    settled(fixture);
    assert_eq!(failed_planner_turns(fixture), 0);
    assert!(blockers(fixture).is_empty(), "{:?}", blockers(fixture));
}

/// Restarts the stopped core and continues to the proposed plan.
fn resumed(fixture: Fixture) -> Fixture {
    let fixture = restart(fixture);
    continued(&fixture);
    fixture
}

fn assert_request_kept(fixture: Fixture) {
    let planner = fixture.core.store.last_turn(&fixture.conversation, PLANNER);
    assert!(planner.unwrap().is_none());
    assert!(blockers(&fixture).is_empty(), "{:?}", blockers(&fixture));
    assert!(events(&fixture, "planning_consultation_failed").is_empty());
    assert_eq!(events(&fixture, "planning_consultation").len(), 2);
    let fixture = resumed(fixture);
    assert_eq!(
        lines(&fixture, ".consultations"),
        ["analysis", "architecture", "architecture"]
    );
}

/// The first steps of a forced stop, so a test can choose what follows them.
fn fence(fixture: &Fixture) {
    std::fs::write(fixture.core.state.join("stopped"), []).unwrap();
    fixture.core.store.interrupt_running_turns().unwrap();
}

#[test]
fn a_forced_stop_keeps_the_request_of_a_cut_off_consultation() {
    let fixture = consulting("architecture");
    force_stop(&fixture);
    settled(&fixture);
    assert_request_kept(fixture);
}

#[test]
fn a_consultation_that_ends_before_the_cancellation_keeps_the_request() {
    let fixture = consulting("architecture");
    fence(&fixture);
    fixture.core.native.shutdown().unwrap();
    settled(&fixture);
    force_stop(&fixture);
    assert_request_kept(fixture);
}

#[test]
fn a_consultation_that_ends_after_the_cancellation_keeps_the_request() {
    let fixture = consulting("architecture");
    fence(&fixture);
    fixture.core.cancel_for_shutdown(&fixture.conversation);
    settled(&fixture);
    force_stop(&fixture);
    assert_request_kept(fixture);
}

#[test]
fn a_planner_consultation_cut_off_by_a_forced_stop_is_started_again() {
    let fixture = planner_consulting();
    force_stop(&fixture);
    settled(&fixture);
    assert!(events(&fixture, "planning_consultation_failed").is_empty());
    let fixture = resumed(fixture);
    // The preparation gets its report again before the planner asks anew.
    assert_eq!(
        lines(&fixture, ".consultations"),
        [
            "analysis",
            "architecture",
            "architecture",
            "architecture",
            "architecture"
        ]
    );
}

#[test]
fn a_consultation_that_really_fails_is_reported() {
    let fixture = consulting("architecture");
    fixture.core.native.shutdown().unwrap();
    wait_for("the failure was not reported", || {
        !blockers(&fixture).is_empty()
    });
    settled(&fixture);
    assert_eq!(events(&fixture, "planning_consultation_failed").len(), 1);
    assert_eq!(failed_planner_turns(&fixture), 1);
    let told = blockers(&fixture);
    assert!(
        told[0].starts_with("Planning preparation failed: "),
        "{told:?}"
    );
}

#[test]
fn a_cancelled_consultation_is_recorded_as_failed_without_a_planner_turn() {
    let fixture = consulting("architecture");
    fixture.core.cancel(&fixture.conversation);
    wait_for("the cancellation was not recorded", || {
        !events(&fixture, "planning_consultation_failed").is_empty()
    });
    std::fs::remove_file(beside_cli(&fixture, ".hold_consultation")).unwrap();
    settled(&fixture);
    assert_eq!(failed_planner_turns(&fixture), 0);
    assert!(blockers(&fixture).is_empty(), "{:?}", blockers(&fixture));
}
