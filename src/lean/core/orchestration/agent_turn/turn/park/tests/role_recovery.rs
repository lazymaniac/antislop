//! Real daemon-restart and focused role-specific recovery fixtures (C1-C4).

use super::recovery::{Parked, parked, settle_with};
use super::*;
use crate::lean::agent::SubmissionState;
use crate::lean::agent_tools::turn_inputs::{ParkedInput, ReadFor};
use crate::lean::core::worktree::paths::{worktree_branch, worktree_path};
use crate::lean::git;
use crate::lean::store::PlanRevision;
use crate::lean::store::parked_turns::{Continuation, LaunchEvidence, ParkPolicy, ParkedTask};
use crate::lean::tasks::{self, Outcome, TaskContract, status};
use crate::lean::turn_result::TurnResult;
use crate::lean::{
    AUDITOR, CODE_REVIEW, ORCHESTRATOR, PLAN_REVIEWER, PLANNER, PLANNER_DRAFT, Startup, TurnCaller,
    TurnSetup,
};
use rusqlite::params;
use serde_json::Map;
use std::fs;
use std::process::Command;
use std::thread;

const HOUR: i64 = 3_600_000;

pub(super) fn init_git_project(dir: &Path) -> String {
    assert!(
        Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(dir.join("base.txt"), "base\n").unwrap();
    git::commit_all(dir, git::CommitPurpose::TestFixture).unwrap()
}

pub(super) fn review_verdict_for(spec: &TaskContract, approved: bool, report: &str) -> String {
    let mut coverage = Map::new();
    let risks = crate::lean::risks::default_for_task(spec);
    for (id, _) in tasks::review_obligations(spec, &risks) {
        coverage.insert(id, json!({"status": "ok", "note": "checked"}));
    }
    json!({
        "type": "review",
        "report": report,
        "verdict": {
            "approved": approved,
            "findings": [],
            "coverage": coverage
        }
    })
    .to_string()
}

/// A reviewer's stored approval.
fn approval(report: &str) -> Value {
    json!({"type":"review","report":report,
        "verdict":{"approved":true,"findings":[],"coverage":{}}})
}

fn completed_json(report: &str, summary: &str, commit_message: &str) -> String {
    json!({
        "type": "completed",
        "report": report,
        "summary": summary,
        "commit_message": commit_message,
    })
    .to_string()
}

/// Ends the work recovery started, before the fixture directory goes away.
pub(super) fn stop(harness: &Harness) {
    harness.core.cancel(&harness.conversation);
    until("idle", || !harness.core.busy());
}

const WORKER_TOOLS: &[&str] = &[
    "ask",
    "complete",
    "current_turn",
    "read_dependency_result",
    "read_evidence",
    "read_task_contract",
    "read_turn_input",
    "record_evidence",
    "report_blocker",
    "wait_for_answer",
];
const PLANNER_TOOLS: &[&str] = &[
    "ask_user",
    "current_turn",
    "finish_turn",
    "inspect_plan_witness",
    "read_audit",
    "read_dependency_result",
    "read_evidence",
    "read_plan_context",
    "read_task_contract",
    "read_turn_input",
    "submit_plan",
];
/// Shared by the independent code review and the audit of a bound plan.
const REVIEWER_TOOLS: &[&str] = &[
    "current_turn",
    "read_dependency_result",
    "read_evidence",
    "read_plan_context",
    "read_task_contract",
    "read_turn_input",
    "record_evidence",
    "review",
];
const PLAN_REVIEWER_TOOLS: &[&str] = &[
    "current_turn",
    "inspect_plan_witness",
    "read_audit",
    "read_dependency_result",
    "read_evidence",
    "read_plan_context",
    "read_planning_result",
    "read_task_contract",
    "read_turn_input",
    "record_evidence",
    "review",
];
const RETAINED: &str = "the input retained with the parked turn";

/// A turn input the parked turn holds, which the CLI double reads back.
fn retained_input(harness: &Harness) -> Vec<ParkedInput> {
    harness.put(".read_input", "retained");
    vec![ParkedInput {
        id: "retained".into(),
        label: "Retained".into(),
        body: RETAINED.into(),
        required: ReadFor::Reference,
        next: None,
        served: Default::default(),
        complete: false,
    }]
}

/// The restored turn served its retained input and offered exactly `tools`.
fn assert_restored(harness: &Harness, turn: &str, tools: &[&str]) {
    let records = |suffix: &str| -> Vec<Value> {
        harness
            .lines(suffix)
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["turn"] == turn)
            .collect()
    };
    let prompts = records(".prompts");
    assert_eq!(prompts[0]["tools"], json!(tools));
    let read = records(".inputs_read");
    assert!(read[0].to_string().contains(RETAINED), "{read:?}");
}

fn park_turn(harness: &Harness, plan_id: Option<&str>, record: &Parked) -> String {
    let turn = harness.running(record, plan_id);
    harness.park_record(record, &turn, None);
    turn
}

fn count_turns(core: &Core, conversation: &str, role: &str) -> i64 {
    core.store
        .db()
        .query_row(
            "SELECT count(*) FROM turns WHERE conversation_id=?1 AND role=?2",
            params![conversation, role],
            |row| row.get(0),
        )
        .unwrap()
}

fn launched_resumes(core: &Core, turn: &str) -> Vec<String> {
    core.store
        .launches(turn)
        .unwrap()
        .into_iter()
        .filter_map(|launch| launch.resume)
        .collect()
}

/// C1: daemon_restart_restores_parked_block: worker same session/turn/round/generation,
/// waiting before reset, same worktree and exactly one worker completion, dependent
/// starts only after approval.
#[test]
fn daemon_restart_restores_parked_block() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r#"
prompt = sys.argv[-1]
if "provider usage limit interrupted" in prompt:
    with open(os.path.join(os.getcwd(), "feature.txt"), "w") as f:
        f.write("delivered from parked worker\n")
    print(json.dumps({"type": "text", "part": {"text": json.dumps({
        "type": "completed",
        "report": "Implemented feature.txt in round 1",
        "summary": "Added feature.txt",
        "commit_message": "feat(demo): add feature file"
    })}}))
    sys.exit(0)
print(json.dumps({"type": "text", "part": {"text": "Approved and completed"}}))
sys.exit(0)
"#,
    );
    let project = harness.directory.path().join("repo");
    std::fs::create_dir(&project).unwrap();
    let base = init_git_project(&project);
    harness.conversation = new_conversation(&harness.core, &project);

    let tasks = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[
                json!({
                    "id": "producer",
                    "title": "Producer",
                    "goal": "Create feature.txt",
                    "change_kind": "code",
                    "kind": "implementation",
                    "acceptance_criteria": [{"id": "C1", "text": "feature.txt exists"}]
                }),
                json!({
                    "id": "dependent",
                    "title": "Dependent",
                    "goal": "Verify feature.txt after producer",
                    "change_kind": "none",
                    "kind": "analysis",
                    "depends_on": ["producer"],
                    "acceptance_criteria": [{"id": "C1", "text": "dependent verified"}]
                }),
            ],
        )
        .unwrap();
    let mut producer = tasks[0].clone();
    let dependent = tasks[1].clone();
    harness.accept(&producer.plan_id);

    let worktree = worktree_path(&harness.core.state, &producer).unwrap();
    let branch = worktree_branch(&harness.core.state, &producer).unwrap();
    git::add_worktree(&project, &worktree, &branch, &base).unwrap();
    producer.base = Some(base);
    producer.round = 1;
    producer.status = status::WORKING.into();
    harness.core.store.update_task(&producer).unwrap();

    let worker_role = format!("worker:{}", producer.id);
    let reset_at = store::now_ms() + HOUR;
    let parked_turn = park_turn(
        &harness,
        Some(&producer.plan_id),
        &Parked {
            session: Some("worker-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::TaskWorker {
                task: producer.id.clone(),
                round: 1,
            },
            policy: ParkPolicy::TaskRound {
                task: producer.id.clone(),
                round: 1,
            },
            cwd: Some(worktree.clone()),
            inputs: retained_input(&harness),
            ..parked(&worker_role)
        },
    );

    harness.reopen(Startup::Resume);

    std::thread::sleep(Duration::from_millis(600));
    let before = harness
        .core
        .store
        .task_by_id(&producer.id)
        .unwrap()
        .unwrap();
    assert_eq!(before.status, "waiting");
    assert_eq!(before.round, 1);
    assert_eq!(before.input_generation, 0);
    assert_eq!(
        harness
            .core
            .store
            .task_by_id(&dependent.id)
            .unwrap()
            .unwrap()
            .status,
        status::QUEUED
    );
    assert_eq!(
        count_turns(
            &harness.core,
            &harness.conversation,
            &format!("worker:{}", dependent.id)
        ),
        0
    );

    harness.advance_to(reset_at + 500);
    until("producer is approved", || {
        harness
            .core
            .store
            .task_by_id(&producer.id)
            .unwrap()
            .unwrap()
            .status
            == status::APPROVED
    });
    until("dependent is approved after producer", || {
        harness
            .core
            .store
            .task_by_id(&dependent.id)
            .unwrap()
            .unwrap()
            .status
            == status::APPROVED
    });

    let events = harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap();
    let approved = events
        .iter()
        .position(|event| {
            event.kind == "task"
                && event.payload["task"] == producer.id.as_str()
                && event.payload["status"] == status::APPROVED
        })
        .expect("producer approval event");
    let dependent_turn = harness.turn(&format!("worker:{}", dependent.id)).unwrap();
    let dependent_started = events
        .iter()
        .position(|event| event.turn_id.as_deref() == Some(dependent_turn.id.as_str()))
        .expect("dependent turn events");
    assert!(
        approved < dependent_started,
        "{approved} {dependent_started}"
    );

    let after = harness
        .core
        .store
        .task_by_id(&producer.id)
        .unwrap()
        .unwrap();
    assert_eq!(after.round, 1, "worker recovery must preserve round 1");
    assert_eq!(after.input_generation, 0);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, &worker_role),
        1
    );
    let worker_turn = harness.turn(&worker_role).unwrap();
    assert_eq!(worker_turn.id, parked_turn);
    assert_eq!(worker_turn.session_id.as_deref(), Some("worker-session-1"));
    assert!(
        harness
            .prompts()
            .iter()
            .any(|(turn, continuation)| turn == &parked_turn && *continuation),
        "expected continuation prompt for original turn: {:?}",
        harness.prompts()
    );
    assert!(
        launched_resumes(&harness.core, &parked_turn).contains(&"worker-session-1".to_owned()),
        "expected native resume worker-session-1: {:?}",
        launched_resumes(&harness.core, &parked_turn)
    );
    assert_restored(&harness, &parked_turn, WORKER_TOOLS);
    let integrated = harness
        .core
        .session_worktree(&harness.conversation, &project)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(integrated.join("feature.txt")).unwrap(),
        "delivered from parked worker\n",
        "feedback={:?}",
        after.feedback
    );
    until("no continuations remain owed", || harness.owed() == 0);
    stop(&harness);
}

/// C2: Real restart fixture for Planner proving native resume identity, no premature
/// launch from pending planning/user message, and single plan proposal settlement.
#[test]
fn parked_role_recovery_planner_resumes_same_session_and_proposes_once() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r##"
prompt = sys.argv[-1]
if "provider usage limit interrupted" in prompt:
    plan = json.dumps({"tasks": [{
        "id": "t1",
        "title": "Analyze repo",
        "goal": "List inputs",
        "kind": "analysis",
        "change_kind": "none",
        "acceptance_criteria": [{"id": "C1", "text": "Done"}]
    }]})
    print(json.dumps({"type": "text", "part": {"text": f"# Recovered Plan\n\n```plan\n{plan}\n```"}}))
    sys.exit(0)
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"##,
    );
    harness
        .core
        .store
        .select_team(&harness.conversation, tasks::Team::SmallChange, "test")
        .unwrap();
    let request = harness
        .core
        .store
        .add_message(&harness.conversation, "user", "Plan the work")
        .unwrap()
        .seq;
    harness
        .core
        .store
        .interview_summary(&harness.conversation, "Requirements summary", request)
        .unwrap();
    harness
        .core
        .store
        .confirm_scope_for_test(&harness.conversation);
    let upto = harness
        .core
        .unanswered(&harness.conversation)
        .unwrap()
        .unwrap();

    let reset_at = store::now_ms() + HOUR;
    let turn = park_turn(
        &harness,
        None,
        &Parked {
            session: Some("planner-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::Planning,
            upto_message: upto,
            inputs: retained_input(&harness),
            ..parked(PLANNER)
        },
    );

    harness.reopen(Startup::Resume);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        harness
            .core
            .store
            .turn_by_id(&turn)
            .unwrap()
            .unwrap()
            .status,
        store::TurnStatus::Parked
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, PLANNER),
        1
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, ORCHESTRATOR),
        0
    );

    harness.advance_to(reset_at + 500);
    until("plan proposed once", || {
        harness
            .core
            .store
            .events_since(&harness.conversation, 0, 500)
            .unwrap()
            .iter()
            .any(|e| e.kind == "plan_proposed")
    });
    until("planner continuation finished", || harness.owed() == 0);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, PLANNER),
        1
    );
    assert!(
        launched_resumes(&harness.core, &turn).contains(&"planner-session-1".to_owned()),
        "{:?}",
        launched_resumes(&harness.core, &turn)
    );
    let proposed = harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "plan_proposed")
        .count();
    assert_eq!(proposed, 1);
    assert_restored(&harness, &turn, PLANNER_TOOLS);
    stop(&harness);
}

/// An approved writer change in a project of its own, and that project.
fn approved_change(harness: &mut Harness) -> (store::Task, PathBuf) {
    let project = harness.directory.path().join("repo");
    std::fs::create_dir(&project).unwrap();
    let base = init_git_project(&project);
    harness.conversation = new_conversation(&harness.core, &project);
    let mut task = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[json!({
                "id": "t1",
                "title": "Task 1",
                "goal": "Deliver change",
                "change_kind": "code",
                "kind": "implementation",
                "acceptance_criteria": [{"id": "C1", "text": "Done"}]
            })],
        )
        .unwrap()
        .remove(0);
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    let branch = worktree_branch(&harness.core.state, &task).unwrap();
    git::add_worktree(&project, &worktree, &branch, &base).unwrap();
    task.base = Some(base.clone());
    task.result = Some(base);
    task.status = status::APPROVED.into();
    harness.core.store.update_task(&task).unwrap();
    (task, project)
}

/// An independent code review of an approved change, parked until the reset.
fn park_code_review(harness: &mut Harness) -> (store::Task, String, i64) {
    let (task, project) = approved_change(harness);
    let (turn, reset_at) = park_review_of(harness, &task, project);
    (task, turn, reset_at)
}

fn park_review_of(harness: &Harness, task: &store::Task, project: PathBuf) -> (String, i64) {
    let reset_at = store::now_ms() + HOUR;
    let turn = park_turn(
        harness,
        Some(&task.plan_id),
        &Parked {
            session: Some("code-review-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::CodeReview {
                plan: task.plan_id.clone(),
            },
            policy: ParkPolicy::Independent,
            cwd: Some(project),
            inputs: retained_input(harness),
            ..parked(&format!("{CODE_REVIEW}:{}", task.id))
        },
    );
    (turn, reset_at)
}

fn notices_with(harness: &Harness, text: &str) -> Vec<Value> {
    harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap()
        .into_iter()
        .map(|event| event.payload)
        .filter(|payload| {
            payload["text"]
                .as_str()
                .is_some_and(|line| line.contains(text))
        })
        .collect()
}

/// The notices of parked turns that could not be recovered.
pub(super) fn recovery_failures(harness: &Harness) -> Vec<Value> {
    notices_with(harness, "could not recover the parked")
}

fn code_review_messages(harness: &Harness) -> usize {
    harness
        .core
        .store
        .messages_by(&harness.conversation, CODE_REVIEW, 0)
        .unwrap()
        .len()
}

fn finished_code_reviews(harness: &Harness) -> usize {
    harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap()
        .iter()
        .filter(|event| event.kind == "code_review" && event.payload["status"] == "done")
        .count()
}

/// Refuses one of the two writes that publish a code review. With it, how
/// many finished events and messages can still be stored.
const REFUSED_REVIEW_WRITES: [(&str, usize, usize); 2] = [
    (
        "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.author='code-review'
           BEGIN SELECT RAISE(ABORT,'disk full'); END",
        1,
        0,
    ),
    (
        "CREATE TRIGGER refuse BEFORE INSERT ON events WHEN NEW.kind='code_review'
           AND json_extract(NEW.payload,'$.status')='done'
           BEGIN SELECT RAISE(ABORT,'disk full'); END",
        0,
        1,
    ),
];

fn execute_sql(harness: &Harness, statement: &str) {
    harness.core.store.db().execute_batch(statement).unwrap();
}

#[test]
fn parked_role_recovery_keeps_an_unpublished_code_review_for_the_next_start() {
    for (refuse, events, messages) in REFUSED_REVIEW_WRITES {
        let mut harness = Harness::new(ProviderKind::Claude);
        let (_, turn, _) = park_code_review(&mut harness);
        settle_with(&harness, &turn, &approval("passed"));
        execute_sql(&harness, refuse);
        harness.reopen(Startup::Resume);
        until("the failed publish is reported", || {
            recovery_failures(&harness).len() == 1
        });
        until("idle", || !harness.core.busy());
        assert_eq!(harness.owed(), 1);
        assert_eq!(finished_code_reviews(&harness), events);
        assert_eq!(code_review_messages(&harness), messages);

        execute_sql(&harness, "DROP TRIGGER refuse");
        harness.reopen(Startup::Resume);
        until("the review is published", || harness.owed() == 0);
        assert_eq!(finished_code_reviews(&harness), 1);
        assert_eq!(code_review_messages(&harness), 1);
        stop(&harness);
    }
}

#[test]
fn a_code_review_stores_what_it_can_and_reports_the_rest() {
    for (refuse, events, messages) in REFUSED_REVIEW_WRITES {
        let mut harness = Harness::with(
            ProviderKind::Claude,
            false,
            r#"
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"#,
        );
        let (task, _) = approved_change(&mut harness);
        execute_sql(&harness, refuse);
        harness
            .core
            .review_change(&harness.conversation, &task.plan_id, &task.id)
            .unwrap();
        until("the failed write is reported", || {
            notices_with(&harness, "could not store the code review of task t1").len() == 1
        });
        assert_eq!(notices_with(&harness, "disk full").len(), 1);
        assert_eq!(finished_code_reviews(&harness), events);
        assert_eq!(code_review_messages(&harness), messages);
        stop(&harness);
    }
}

/// The project may get other checks while the review is parked; what is recorded
/// are the checks the reviewer was given.
#[test]
fn parked_role_recovery_code_review_records_the_checks_it_started_with() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (task, project) = approved_change(&mut harness);
    let started = |text: &str| {
        let selection = json!([{"id": "R900", "text": text}]).to_string();
        let store = &harness.core.store;
        let retained = store.publish_durable_text(&selection).unwrap();
        let payload = json!({"id": task.id, "status": "running",
            "selected_risks": {"session_content": retained.reference, "count": 1}});
        store
            .append_event(&harness.conversation, None, None, "code_review", &payload)
            .unwrap();
        selection
    };
    started("An earlier review");
    let given = started("The parked review");
    let (turn, _) = park_review_of(&harness, &task, project);
    started("A later review");
    settle_with(&harness, &turn, &approval("passed"));
    harness.reopen(Startup::Resume);
    until("the review is published", || harness.owed() == 0);

    let store = &harness.core.store;
    let finished = store
        .events_since(&harness.conversation, 0, 500)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "code_review" && event.payload["status"] == "done")
        .unwrap();
    let recorded = store
        .session_content(&harness.conversation, finished.seq, "selected_risks", 0)
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&recorded.text).unwrap(),
        serde_json::from_str::<Value>(&given).unwrap()
    );
    stop(&harness);
}

/// The project checks judge a worker's answer before its reviewer does, also
/// when a restart recovered that answer.
#[test]
fn parked_role_recovery_checks_a_recovered_worker_answer_before_its_review() {
    let mut harness = Harness::new(ProviderKind::Claude);
    // Passes without the worker's change, so the failure is the worker's.
    harness.config.verification.commands = vec!["test ! -e delivered.txt".into()];
    let (mut task, _) = approved_change(&mut harness);
    task.status = status::PROPOSED.into();
    harness.core.store.update_task(&task).unwrap();
    harness.accept(&task.plan_id);
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    std::fs::write(worktree.join("delivered.txt"), "delivered\n").unwrap();
    task.round = 1;
    task.result = None;
    task.status = status::WORKING.into();
    harness.core.store.update_task(&task).unwrap();
    let worker = Parked {
        session: Some("worker-session".into()),
        policy: ParkPolicy::TaskRound {
            task: task.id.clone(),
            round: 1,
        },
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 1,
        },
        cwd: Some(worktree),
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = park_turn(&harness, Some(&task.plan_id), &worker);
    let result = json!({"type":"completed","report":"Delivered","summary":"Delivered",
        "commit_message":"feat: deliver the file"});
    settle_with(&harness, &turn, &result);

    harness.reopen(Startup::Resume);
    until("the failed check goes back to the worker", || {
        notices_with(&harness, "went back to its worker before review").len() == 1
    });
    until("the worker is asked again", || {
        count_turns(&harness.core, &harness.conversation, &worker.role) == 2
    });
    let reviewer = format!("reviewer:{}", task.id);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, &reviewer),
        0
    );
    stop(&harness);
}

/// C2: Real restart fixture for independent code-review (`SessionPolicy::Independent`)
/// proving verified native resume identity, exact scope, single publication, no generic wake.
#[test]
fn parked_role_recovery_independent_code_review_resumes_same_session_and_publishes_once() {
    // How many of the review's two writes an earlier daemon had stored.
    for stored in 0..=2 {
        let mut harness = Harness::with(
            ProviderKind::Claude,
            false,
            r#"
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"#,
        );
        let (task, turn, reset_at) = park_code_review(&mut harness);
        let role = format!("{CODE_REVIEW}:{}", task.id);

        if stored > 0 {
            settle_with(&harness, &turn, &approval("passed"));
            harness
                .core
                .store
                .append_event(
                    &harness.conversation,
                    None,
                    Some(&task.plan_id),
                    "code_review",
                    &json!({"id": "t1", "status": "done"}),
                )
                .unwrap();
            if stored == 2 {
                harness
                    .core
                    .store
                    .add_message(
                        &harness.conversation,
                        CODE_REVIEW,
                        "[code review of task t1 \"Task 1\", requested by the user]\nNo findings.",
                    )
                    .unwrap();
            }
            harness.reopen(Startup::Resume);
        } else {
            harness.reopen(Startup::Resume);
            std::thread::sleep(Duration::from_millis(600));
            assert_eq!(
                harness
                    .core
                    .store
                    .turn_by_id(&turn)
                    .unwrap()
                    .unwrap()
                    .status,
                store::TurnStatus::Parked
            );
            harness.advance_to(reset_at + 500);
        }
        until("code review message published", || {
            code_review_messages(&harness) > 0
        });
        until("continuation finished", || harness.owed() == 0);

        assert_eq!(count_turns(&harness.core, &harness.conversation, &role), 1);
        assert_eq!(
            harness.turn(&role).unwrap().session_id.as_deref(),
            Some("code-review-session-1")
        );
        assert_eq!(
            launched_resumes(&harness.core, &turn).contains(&"code-review-session-1".to_owned()),
            stored == 0,
            "{:?}",
            launched_resumes(&harness.core, &turn)
        );
        assert_eq!(code_review_messages(&harness), 1);
        assert_eq!(finished_code_reviews(&harness), 1);

        if stored == 0 {
            assert_restored(&harness, &turn, REVIEWER_TOOLS);
        }

        harness.reopen(Startup::Resume);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(harness.count("code_review"), 1);
        assert_eq!(code_review_messages(&harness), 1);
        stop(&harness);
    }
}

/// C2: Real restart fixture for independent Audit gate (`SessionPolicy::Independent`),
/// proving no premature launch and single settlement with verified native resume identity.
#[test]
fn parked_role_recovery_audit_gate_resumes_without_premature_wake() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r#"
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"#,
    );
    let mut task = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[json!({
                "id": "only",
                "title": "Only",
                "goal": "List inputs",
                "change_kind": "none",
                "kind": "analysis",
                "acceptance_criteria": [{"id": "C1", "text": "Done"}]
            })],
        )
        .unwrap()
        .remove(0);
    harness.accept(&task.plan_id);
    task.status = status::APPROVED.into();
    task.report = Some("done".into());
    harness.core.store.update_task(&task).unwrap();

    let reset_at = store::now_ms() + HOUR;
    let turn = park_turn(
        &harness,
        Some(&task.plan_id),
        &Parked {
            session: Some("audit-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::Audit {
                plan: task.plan_id.clone(),
            },
            inputs: retained_input(&harness),
            policy: ParkPolicy::Independent,
            ..parked(AUDITOR)
        },
    );

    harness.reopen(Startup::Resume);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        harness
            .core
            .store
            .turn_by_id(&turn)
            .unwrap()
            .unwrap()
            .status,
        store::TurnStatus::Parked
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, AUDITOR),
        1
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, ORCHESTRATOR),
        0
    );

    harness.advance_to(reset_at + 500);
    until("plan report published", || {
        harness
            .core
            .store
            .events_since(&harness.conversation, 0, 500)
            .unwrap()
            .iter()
            .any(|e| e.kind == "plan_report_published")
    });
    until("audit continuation finished", || harness.owed() == 0);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, AUDITOR),
        1
    );
    assert!(
        launched_resumes(&harness.core, &turn).contains(&"audit-session-1".to_owned()),
        "{:?}",
        launched_resumes(&harness.core, &turn)
    );
    let published = harness
        .core
        .store
        .events_since(&harness.conversation, 0, 500)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "plan_report_published")
        .count();
    assert_eq!(published, 1);
    assert_restored(&harness, &turn, REVIEWER_TOOLS);
    stop(&harness);
}

/// C2: Unknown-reset repeated probes keep the original turn until accepted.
#[test]
fn parked_role_recovery_unknown_reset_probes_until_accepted() {
    let mut harness = Harness::new(ProviderKind::Claude);
    harness.refuse(1, LIMIT);
    let turn = park_turn(
        &harness,
        None,
        &Parked {
            session: Some("probe-session-1".into()),
            reset_at_ms: None,
            continuation: Continuation::Orchestration,
            ..parked(ORCHESTRATOR)
        },
    );

    harness.reopen(Startup::Resume);
    until("turn settles after repeated probe", || {
        harness.core.store.park_receipt(&turn).unwrap().is_some()
    });
    assert_eq!(
        harness
            .core
            .store
            .turn_by_id(&turn)
            .unwrap()
            .unwrap()
            .status,
        store::TurnStatus::Done
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, ORCHESTRATOR),
        1
    );
    assert!(
        harness
            .prompts()
            .iter()
            .all(|(id, continuation)| id == &turn && *continuation),
        "unknown-reset probes must only send continuation prompts: {:?}",
        harness.prompts()
    );
    until("idle", || !harness.core.busy());
    stop(&harness);
}

/// C3: Crash at wake (claimed) and after terminal receipt before role completion;
/// reopen completes original once without redoing partial effects while unrelated
/// runnable work in the same conversation proceeds.
#[test]
fn parked_role_recovery_crash_at_wake_and_after_receipt_completes_once_while_unrelated_runs() {
    for crash_after_receipt in [false, true] {
        let mut harness = Harness::with(
            ProviderKind::Claude,
            false,
            r#"
prompt = sys.argv[-1]
if "review" in prompt.lower():
    print(json.dumps({"type": "text", "part": {"text": "Approved"}}))
    sys.exit(0)
print(json.dumps({"type": "text", "part": {"text": json.dumps({
    "type": "completed",
    "report": "Completed work",
    "summary": "Done",
    "commit_message": "feat: complete task"
})}}))
sys.exit(0)
"#,
        );
        let tasks = harness
            .core
            .store
            .add_plan(
                &harness.conversation,
                &[
                    json!({
                        "id": "parked",
                        "title": "Parked",
                        "goal": "Complete parked work",
                        "change_kind": "none",
                        "kind": "analysis",
                        "acceptance_criteria": [{"id": "C1", "text": "Done"}]
                    }),
                    json!({
                        "id": "unrelated",
                        "title": "Unrelated",
                        "goal": "Run independently",
                        "change_kind": "none",
                        "kind": "analysis",
                        "acceptance_criteria": [{"id": "C1", "text": "Done"}]
                    }),
                ],
            )
            .unwrap();
        let mut parked_task = tasks[0].clone();
        let unrelated_task = tasks[1].clone();
        harness.accept(&parked_task.plan_id);

        parked_task.round = 1;
        parked_task.status = status::WORKING.into();
        harness.core.store.update_task(&parked_task).unwrap();

        let worker_role = format!("worker:{}", parked_task.id);
        let reset_at = store::now_ms() + HOUR;
        let turn = park_turn(
            &harness,
            Some(&parked_task.plan_id),
            &Parked {
                session: Some("c3-session-1".into()),
                reset_at_ms: Some(reset_at),
                continuation: Continuation::TaskWorker {
                    task: parked_task.id.clone(),
                    round: 1,
                },
                policy: ParkPolicy::TaskRound {
                    task: parked_task.id.clone(),
                    round: 1,
                },
                ..parked(&worker_role)
            },
        );

        if crash_after_receipt {
            let result = json!({
                "type": "completed",
                "report": "Receipt report",
                "summary": "Receipt summary",
                "commit_message": "feat: receipt",
            });
            settle_with(&harness, &turn, &result);
        } else {
            harness.core.store.claim_parked(&turn).unwrap().unwrap();
        }

        harness.reopen(Startup::Resume);
        harness
            .core
            .maybe_continue_plan(&harness.conversation, &parked_task.plan_id)
            .unwrap();
        until("unrelated task completes while parked task waits", || {
            harness
                .core
                .store
                .task_by_id(&unrelated_task.id)
                .unwrap()
                .unwrap()
                .status
                == status::APPROVED
        });

        if !crash_after_receipt {
            assert_eq!(
                harness
                    .core
                    .store
                    .task_by_id(&parked_task.id)
                    .unwrap()
                    .unwrap()
                    .status,
                "waiting"
            );
            harness.advance_to(reset_at + 500);
        }

        until("parked task is approved", || {
            harness
                .core
                .store
                .task_by_id(&parked_task.id)
                .unwrap()
                .unwrap()
                .status
                == status::APPROVED
        });
        let after = harness
            .core
            .store
            .task_by_id(&parked_task.id)
            .unwrap()
            .unwrap();
        assert_eq!(after.round, 1);
        assert_eq!(
            count_turns(&harness.core, &harness.conversation, &worker_role),
            1
        );
        assert_eq!(
            count_turns(
                &harness.core,
                &harness.conversation,
                &format!("reviewer:{}", parked_task.id)
            ),
            1
        );
        if crash_after_receipt {
            assert!(
                !harness.prompts().iter().any(|(id, _)| id == &turn),
                "crash after terminal receipt must not relaunch the worker CLI: {:?}",
                harness.prompts()
            );
        }
        until("no continuations owed", || harness.owed() == 0);
        stop(&harness);
    }
}

/// C4: Real role recovery for unsubmitted startup with late identity and
/// accepted/uncertain unbound park after reopen.
#[test]
fn parked_role_recovery_unsubmitted_startup_late_identity_and_unbound_hold() {
    {
        let mut harness = Harness::new(ProviderKind::Claude);
        let reset_at = store::now_ms() + HOUR;
        let turn = park_turn(
            &harness,
            None,
            &Parked {
                session: None,
                state: SubmissionState::ProvenUnsubmitted,
                reset_at_ms: Some(reset_at),
                continuation: Continuation::Orchestration,
                ..parked(ORCHESTRATOR)
            },
        );
        harness.reopen(Startup::Resume);
        harness.advance_to(reset_at + 500);
        until("unsubmitted turn settles", || {
            harness.core.store.park_receipt(&turn).unwrap().is_some()
        });
        assert_eq!(harness.prompts(), [(turn.clone(), false)]);
        assert!(harness.turn(ORCHESTRATOR).unwrap().session_id.is_some());
        until("idle", || !harness.core.busy());
    }

    {
        let mut harness = Harness::new(ProviderKind::Claude);
        let mut task = harness
            .core
            .store
            .add_plan(
                &harness.conversation,
                &[json!({
                    "id": "held",
                    "title": "Held",
                    "goal": "Hold on unresolved identity",
                    "change_kind": "none",
                    "kind": "analysis",
                    "acceptance_criteria": [{"id": "C1", "text": "Done"}]
                })],
            )
            .unwrap()
            .remove(0);
        harness.accept(&task.plan_id);
        task.round = 1;
        task.status = status::WORKING.into();
        harness.core.store.update_task(&task).unwrap();
        let role = format!("worker:{}", task.id);
        let reset_at = store::now_ms() + HOUR;
        let turn = park_turn(
            &harness,
            Some(&task.plan_id),
            &Parked {
                session: None,
                reset_at_ms: Some(reset_at),
                continuation: Continuation::TaskWorker {
                    task: task.id.clone(),
                    round: 1,
                },
                policy: ParkPolicy::TaskRound {
                    task: task.id.clone(),
                    round: 1,
                },
                ..parked(&role)
            },
        );
        harness.reopen(Startup::Resume);
        harness.advance_to(reset_at + 500);
        until("raw diagnostic notice emitted", || {
            harness
                .core
                .store
                .events_since(&harness.conversation, 0, 500)
                .unwrap()
                .iter()
                .any(|e| {
                    e.kind == "notice"
                        && e.payload["text"].as_str().is_some_and(|t| {
                            t.contains("cannot resume automatically") && t.contains(LIMIT)
                        })
                })
        });
        assert!(
            harness.prompts().is_empty(),
            "unresolved identity must not launch"
        );
        assert_eq!(
            harness
                .core
                .store
                .task_by_id(&task.id)
                .unwrap()
                .unwrap()
                .status,
            "waiting"
        );
        harness.core.cancel(&harness.conversation);
        until("cancelled cleanly", || {
            harness
                .core
                .store
                .turn_by_id(&turn)
                .unwrap()
                .unwrap()
                .status
                == store::TurnStatus::Cancelled
        });
        assert_eq!(
            harness
                .core
                .store
                .task_by_id(&task.id)
                .unwrap()
                .unwrap()
                .status,
            status::CANCELLED
        );
    }

    {
        let mut harness = Harness::new(ProviderKind::Claude);
        let reset_at = store::now_ms() + HOUR;
        let turn = park_turn(
            &harness,
            None,
            &Parked {
                session: None,
                reset_at_ms: Some(reset_at),
                continuation: Continuation::Orchestration,
                ..parked(ORCHESTRATOR)
            },
        );
        harness
            .core
            .store
            .db()
            .execute(
                "INSERT INTO turn_launches(turn_id,evidence,recorded_ms) VALUES(?1,?2,?3)",
                params![
                    &turn,
                    serde_json::to_string(&LaunchEvidence {
                        invocation: "inv-1".into(),
                        resume: None,
                        pid: None,
                        started_ms: store::now_ms(),
                        metadata: vec!["session:late-verified-id".into()],
                    })
                    .unwrap(),
                    store::now_ms()
                ],
            )
            .unwrap();
        harness.reopen(Startup::Resume);
        harness.advance_to(reset_at + 500);
        until("late-bound turn settles", || {
            harness.core.store.park_receipt(&turn).unwrap().is_some()
        });
        assert_eq!(
            harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref(),
            Some("late-verified-id")
        );
        assert_eq!(harness.prompts(), [(turn.clone(), true)]);
        assert!(
            launched_resumes(&harness.core, &turn).contains(&"late-verified-id".to_owned()),
            "{:?}",
            launched_resumes(&harness.core, &turn)
        );
        until("idle", || !harness.core.busy());
    }
}

/// A writer task whose integration repair was asked for, as the repair records
/// it.
fn conflicted(harness: &mut Harness, batch: bool) -> (PathBuf, store::Task) {
    let project = harness.directory.path().join("repo");
    std::fs::create_dir(&project).unwrap();
    let base = init_git_project(&project);
    harness.conversation = new_conversation(&harness.core, &project);
    let contract = |id: &str| {
        json!({
            "id": id,
            "title": id,
            "goal": "Fix conflict",
            "change_kind": "code",
            "kind": "implementation",
            "acceptance_criteria": [{"id": "C1", "text": "Conflict repaired"}]
        })
    };
    let mut closing = contract("closing");
    closing["depends_on"] = json!(if batch {
        &["producer", "later"][..]
    } else {
        &["producer"][..]
    });
    closing["integration_batch"] = json!(batch);
    let mut contracts = vec![contract("producer"), closing];
    if batch {
        contracts.push(contract("later"));
    }
    let mut tasks = harness
        .core
        .store
        .add_plan(&harness.conversation, &contracts)
        .unwrap();
    let mut producer = tasks.remove(0);
    let mut task = tasks.remove(0);
    harness.accept(&task.plan_id);

    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    let branch = worktree_branch(&harness.core.state, &task).unwrap();
    git::add_worktree(&project, &worktree, &branch, &base).unwrap();
    std::fs::write(worktree.join("base.txt"), "repaired content\n").unwrap();
    let change = git::commit_all(&worktree, git::CommitPurpose::TaskResult).unwrap();
    producer.base = Some(base.clone());
    producer.result = Some(change.clone());
    producer.status = status::APPROVED.into();
    harness.core.store.update_task(&producer).unwrap();
    if let Some(mut later) = tasks.pop() {
        git::ok(&worktree, &["reset", "--hard", &base]).unwrap();
        std::fs::write(worktree.join("later.txt"), "later producer\n").unwrap();
        later.base = Some(base.clone());
        later.result = Some(git::commit_all(&worktree, git::CommitPurpose::TaskResult).unwrap());
        later.status = status::APPROVED.into();
        harness.core.store.update_task(&later).unwrap();
        git::ok(&worktree, &["reset", "--hard", &change]).unwrap();
    }

    task.base = Some(base.clone());
    task.result = Some(change.clone());
    task.round = 1;
    task.status = status::WORKING.into();
    task.feedback = Some(json!({
        "round": 1,
        "integration_repairs": 1,
        "repair_context": {
            "base": base,
            "onto": base,
            "change": change,
            "files": ["base.txt"],
            "outcome": Outcome::Conflict.name(),
            "after_turn": 0,
        }
    }));
    harness.core.store.update_task(&task).unwrap();
    (project, task)
}

/// The same task, with the turn that was asked to repair it and its answer.
fn repairable(harness: &mut Harness, batch: bool) -> (PathBuf, store::Task, String, String) {
    let (project, task) = conflicted(harness, batch);
    let turn = harness
        .core
        .store
        .start_turn(
            &harness.conversation,
            &format!("worker:{}", task.id),
            "claude",
            0,
            Some(&task.plan_id),
        )
        .unwrap()
        .id;
    let answer = completed_json(
        "Resolved conflict cleanly",
        "Resolved conflict",
        "fix: resolve conflict",
    );
    (project, task, turn, answer)
}

/// Focused caller test: IntegrationRepair recovery applies the repair report and
/// queues one review, also when applied again after a stop.
#[test]
fn parked_role_recovery_integration_repair_applies_result_and_queues_one_review() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (_, mut task, turn, answer) = repairable(&mut harness, false);
    let conversation = harness.conversation.clone();
    let reviewer = format!("reviewer:{}", task.id);
    for _ in 0..2 {
        harness
            .core
            .recover_integration_repair(
                &conversation,
                &mut task,
                &turn,
                Some(answer.clone()),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(task.status, status::QUEUED);
        assert_eq!(task.report.as_deref(), Some("Resolved conflict cleanly"));
        let mail = harness
            .core
            .store
            .pending_mail(&conversation, &reviewer)
            .unwrap();
        assert_eq!(mail.len(), 1);
    }
}

/// A repair turn parked on a limit resumes its own session after a restart, and
/// its answer is reviewed once and landed.
#[test]
fn parked_role_recovery_integration_repair_resumes_same_session_and_lands_once() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r#"
if "provider usage limit interrupted" in sys.argv[-1]:
    answer = json.dumps({"type": "completed", "report": "Resolved conflict cleanly",
        "summary": "Resolved conflict", "commit_message": "fix: resolve conflict"})
else:
    answer = "Reviewed the repair"
print(json.dumps({"type": "text", "part": {"text": answer}}))
sys.exit(0)
"#,
    );
    let (project, task) = conflicted(&mut harness, false);
    // The review that follows reads the producer's stored result.
    let store = &harness.core.store;
    let producer = store
        .task_in_plan_by_id(&task.plan_id, "producer")
        .unwrap()
        .unwrap();
    let produced = store
        .start_turn(
            &harness.conversation,
            &format!("worker:{}", producer.id),
            "claude",
            0,
            Some(&task.plan_id),
        )
        .unwrap()
        .id;
    let result = completed_json("Changed base.txt", "Changed base.txt", "fix: change base");
    store
        .save_turn_result(&produced, &TurnResult::decode(&result))
        .unwrap();
    store
        .finish_turn(&produced, store::TurnStatus::Done, None)
        .unwrap();
    let worker = format!("worker:{}", task.id);
    let reset_at = store::now_ms() + HOUR;
    let turn = park_turn(
        &harness,
        Some(&task.plan_id),
        &Parked {
            session: Some("repair-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::IntegrationRepair {
                task: task.id.clone(),
                round: 1,
            },
            policy: ParkPolicy::TaskRound {
                task: task.id.clone(),
                round: 1,
            },
            cwd: Some(worktree_path(&harness.core.state, &task).unwrap()),
            inputs: retained_input(&harness),
            ..parked(&worker)
        },
    );
    let current = |harness: &Harness| harness.core.store.task_by_id(&task.id).unwrap().unwrap();

    harness.reopen(Startup::Resume);
    thread::sleep(Duration::from_millis(600));
    assert_eq!(current(&harness).status, status::WAITING);
    assert!(harness.prompts().is_empty(), "{:?}", harness.prompts());

    harness.advance_to(reset_at + 500);
    until("the repaired task is approved", || {
        current(&harness).status == status::APPROVED
    });
    until("no continuations remain owed", || harness.owed() == 0);

    let reviewer = format!("reviewer:{}", task.id);
    let repaired = harness.turn(&worker).unwrap();
    assert_eq!(repaired.id, turn);
    assert_eq!(repaired.session_id.as_deref(), Some("repair-session-1"));
    assert!(
        launched_resumes(&harness.core, &turn).contains(&"repair-session-1".to_owned()),
        "{:?}",
        launched_resumes(&harness.core, &turn)
    );
    assert_restored(&harness, &turn, WORKER_TOOLS);
    let session = harness
        .core
        .session_worktree(&harness.conversation, &project)
        .unwrap();
    assert_eq!(
        fs::read_to_string(session.join("base.txt")).unwrap(),
        "repaired content\n"
    );
    let landed = format!("{}..HEAD", task.base.as_deref().unwrap());
    let assert_landed_once = |harness: &Harness| {
        assert_eq!(harness.count("integration"), 1);
        assert_eq!(
            git::ok(&session, &["rev-list", "--count", &landed]).unwrap(),
            "1"
        );
        for role in [&worker, &reviewer] {
            assert_eq!(count_turns(&harness.core, &harness.conversation, role), 1);
        }
    };
    assert_landed_once(&harness);

    // The double answers no audit, so the plan is stopped before the reopen.
    stop(&harness);
    harness.reopen(Startup::Resume);
    thread::sleep(Duration::from_millis(600));
    assert_landed_once(&harness);
    assert_eq!(current(&harness).status, status::APPROVED);
    stop(&harness);
}

/// A recovered repair of a final landing integrates from the repair's target, so
/// the moved session branch needs no second repair.
#[test]
fn parked_role_recovery_batch_repair_lands_on_the_moved_session() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (project, mut task, turn, answer) = repairable(&mut harness, true);
    let conversation = harness.conversation.clone();
    let session = harness
        .core
        .session_worktree(&conversation, &project)
        .unwrap();
    std::fs::write(session.join("base.txt"), "session\n").unwrap();
    let onto = git::commit_all(&session, git::CommitPurpose::TestFixture).unwrap();
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    let base = task.base.clone().unwrap();
    // Another subject than the producer's own commit: two equal commits of the
    // same second would share one hash.
    let change = git::squash(&worktree, &base, git::CommitPurpose::WorkspaceSnapshot).unwrap();
    std::fs::write(worktree.join("base.txt"), "session and repaired\n").unwrap();
    let later = harness
        .core
        .store
        .task_in_plan_by_id(&task.plan_id, "later")
        .unwrap()
        .unwrap();
    harness
        .core
        .store
        .db()
        .execute(
            "UPDATE tasks SET spec=json_set(spec,'$.change_kind','none') WHERE id=?1",
            [&later.id],
        )
        .unwrap();
    task.result = Some(change.clone());
    let feedback = task.feedback.as_mut().unwrap();
    // Assembly records code producers only, so the other one stays unbatched.
    feedback["batch_completed"] = json!(["producer"]);
    feedback["repair_context"]["onto"] = json!(onto);
    feedback["repair_context"]["change"] = json!(change);
    harness.core.store.update_task(&task).unwrap();

    harness
        .core
        .recover_integration_repair(
            &conversation,
            &mut task,
            &turn,
            Some(answer),
            &AtomicBool::new(false),
        )
        .unwrap();

    assert_eq!(task.status, status::APPROVED, "{:?}", task.feedback);
    assert_eq!(task.feedback.as_ref().unwrap()["integration_repairs"], 1);
    let report = task.report.as_deref().unwrap();
    assert!(report.starts_with("Resolved conflict cleanly"), "{report}");
    let worker = format!("worker:{}", task.id);
    assert_eq!(count_turns(&harness.core, &conversation, &worker), 1);
    assert_eq!(
        task.feedback.as_ref().unwrap()["batch_completed"],
        json!(["producer"])
    );
    assert_eq!(
        std::fs::read_to_string(session.join("base.txt")).unwrap(),
        "session and repaired\n"
    );
    stop(&harness);
}

/// A recovered repair of a producer's change goes back to the plan anchor and
/// assembles the producers after it, also when it is applied again after a stop
/// that followed marking the repaired one.
#[test]
fn parked_role_recovery_batch_repair_keeps_every_producer_after_a_stop() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (project, mut task, turn, answer) = repairable(&mut harness, true);
    let conversation = harness.conversation.clone();
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    git::ok(
        &worktree,
        &["reset", "--hard", task.base.as_deref().unwrap()],
    )
    .unwrap();
    std::fs::write(worktree.join("earlier.txt"), "earlier producer\n").unwrap();
    let onto = git::commit_all(&worktree, git::CommitPurpose::TestFixture).unwrap();
    std::fs::write(worktree.join("base.txt"), "repaired content\n").unwrap();
    task.feedback.as_mut().unwrap()["repair_context"]["onto"] = json!(onto);
    harness.core.store.update_task(&task).unwrap();
    let recover = |task: &mut store::Task, cancelled: bool| {
        harness.core.recover_integration_repair(
            &conversation,
            task,
            &turn,
            Some(answer.clone()),
            &AtomicBool::new(cancelled),
        )
    };

    recover(&mut task, true).unwrap_err();
    let mut task = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(
        task.feedback.as_ref().unwrap()["batch_completed"],
        json!(["producer"])
    );
    recover(&mut task, false).unwrap();

    assert_eq!(task.status, status::APPROVED, "{:?}", task.feedback);
    assert_eq!(
        task.feedback.as_ref().unwrap()["batch_completed"],
        json!(["later", "producer"])
    );
    let session = harness
        .core
        .session_worktree(&conversation, &project)
        .unwrap();
    for (file, content) in [
        ("base.txt", "repaired content\n"),
        ("earlier.txt", "earlier producer\n"),
        ("later.txt", "later producer\n"),
    ] {
        assert_eq!(
            std::fs::read_to_string(session.join(file)).unwrap(),
            content,
            "{file}"
        );
    }
    stop(&harness);
}

/// A recovered repair of the last producer's change describes the finished batch,
/// as assembly does without a stop.
#[test]
fn parked_role_recovery_batch_repair_of_the_last_producer_describes_the_batch() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (_, mut task, turn, answer) = repairable(&mut harness, true);
    let conversation = harness.conversation.clone();
    let later = harness
        .core
        .store
        .task_in_plan_by_id(&task.plan_id, "later")
        .unwrap()
        .unwrap();
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    std::fs::write(worktree.join("later.txt"), "later producer\n").unwrap();
    let feedback = task.feedback.as_mut().unwrap();
    feedback["batch_completed"] = json!(["producer"]);
    feedback["repair_context"]["change"] = json!(later.result);
    harness.core.store.update_task(&task).unwrap();

    harness
        .core
        .recover_integration_repair(
            &conversation,
            &mut task,
            &turn,
            Some(answer),
            &AtomicBool::new(false),
        )
        .unwrap();

    assert_eq!(task.status, status::APPROVED, "{:?}", task.feedback);
    let report = task.report.as_deref().unwrap();
    assert!(
        report.starts_with(
            "Integrated all accepted code task results after their producers completed."
        ),
        "{report}"
    );
    stop(&harness);
}

/// A stop between asking for a second repair and starting its turn leaves the
/// first answer owed: applying it again must not count as that second repair.
#[test]
fn parked_role_recovery_batch_repair_answer_never_repairs_a_later_conflict() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r#"
if "Integration conflict repair" in sys.argv[-1]:
    for name, text in [("base.txt", "both producers\n"), ("later.txt", "later producer\n")]:
        with open(os.path.join(os.getcwd(), name), "w") as f:
            f.write(text)
    print(json.dumps({"type": "text", "part": {"text": json.dumps({
        "type": "completed",
        "report": "Reconciled the later producer",
        "summary": "Reconciled the later producer",
        "commit_message": "fix: reconcile the later producer"
    })}}))
    sys.exit(0)
"#,
    );
    let (project, mut task, turn, answer) = repairable(&mut harness, true);
    let conversation = harness.conversation.clone();
    let worker = format!("worker:{}", task.id);
    let mut later = harness
        .core
        .store
        .task_in_plan_by_id(&task.plan_id, "later")
        .unwrap()
        .unwrap();
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    git::ok(
        &worktree,
        &["reset", "--hard", task.base.as_deref().unwrap()],
    )
    .unwrap();
    std::fs::write(worktree.join("base.txt"), "later producer\n").unwrap();
    std::fs::write(worktree.join("later.txt"), "later producer\n").unwrap();
    later.result = Some(git::commit_all(&worktree, git::CommitPurpose::TaskResult).unwrap());
    harness.core.store.update_task(&later).unwrap();
    git::ok(
        &worktree,
        &["reset", "--hard", task.result.as_deref().unwrap()],
    )
    .unwrap();
    let recover = |task: &mut store::Task| {
        harness.core.recover_integration_repair(
            &conversation,
            task,
            &turn,
            Some(answer.clone()),
            &AtomicBool::new(false),
        )
    };

    harness
        .core
        .store
        .db()
        .execute_batch(
            "CREATE TRIGGER stop_turns BEFORE INSERT ON turns
             BEGIN SELECT RAISE(ABORT,'stopped'); END;",
        )
        .unwrap();
    recover(&mut task).unwrap_err();
    harness
        .core
        .store
        .db()
        .execute_batch("DROP TRIGGER stop_turns;")
        .unwrap();
    let mut task = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(
        task.feedback.as_ref().unwrap()["batch_completed"],
        json!(["producer"])
    );
    recover(&mut task).unwrap();

    assert_eq!(task.status, status::APPROVED, "{:?}", task.feedback);
    assert_eq!(count_turns(&harness.core, &conversation, &worker), 2);
    assert_eq!(
        task.feedback.as_ref().unwrap()["batch_completed"],
        json!(["later", "producer"])
    );
    let session = harness
        .core
        .session_worktree(&conversation, &project)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(session.join("base.txt")).unwrap(),
        "both producers\n"
    );
    stop(&harness);
}

/// A recovered manual review without a verdict updates its task once: a
/// question keeps it waiting and a failed reviewer stops it.
#[test]
fn parked_role_recovery_manual_review_ends_once_without_a_verdict() {
    for failed in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let project = harness.directory.path().join("repo");
        std::fs::create_dir(&project).unwrap();
        let base = init_git_project(&project);
        harness.conversation = new_conversation(&harness.core, &project);
        let mut task = harness.accepted_task();
        task.base = Some(base.clone());
        task.result = Some(base);
        task.round = 1;
        task.status = status::REVIEWING.into();
        harness.core.store.update_task(&task).unwrap();
        let turn = park_turn(
            &harness,
            Some(&task.plan_id),
            &Parked {
                policy: ParkPolicy::TaskRound {
                    task: task.id.clone(),
                    round: 1,
                },
                continuation: Continuation::ManualReview {
                    task: task.id.clone(),
                    round: 1,
                },
                ..parked(&format!("reviewer:{}", task.id))
            },
        );
        if failed {
            let claim = harness.core.store.claim_parked(&turn).unwrap().unwrap();
            harness
                .core
                .store
                .finish_parked(
                    &turn,
                    Some(&claim.token),
                    store::TurnStatus::Failed,
                    Some("reviewer exited"),
                )
                .unwrap();
        } else {
            let request = harness
                .core
                .store
                .ask_agent_question(&harness.conversation, &turn, "side", "Which side wins?")
                .unwrap();
            let result = json!({"type":"needs_input","request":request,"checkpoint":"half read"});
            settle_with(&harness, &turn, &result);
        }
        let expected = if failed {
            status::FAILED
        } else {
            status::WAITING
        };
        for _ in 0..2 {
            harness.reopen(Startup::Resume);
            until("no continuations are owed", || harness.owed() == 0);
            until("idle", || !harness.core.busy());
            let saved = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
            assert_eq!(saved.status, expected, "{:?}", saved.report);
            let failures = recovery_failures(&harness);
            assert!(failures.is_empty(), "{failures:?}");
        }
        stop(&harness);
    }
}

/// Focused caller test: ManualReview recovery applies the verdict once and leaves
/// the approved snapshot waiting for the user's consent.
#[test]
fn parked_role_recovery_manual_review_applies_verdict_once_and_awaits_consent() {
    let harness = Harness::new(ProviderKind::Claude);
    let project = harness.directory.path().join("repo");
    std::fs::create_dir(&project).unwrap();
    let base = init_git_project(&project);
    let conversation = new_conversation(&harness.core, &project);

    std::fs::write(project.join("base.txt"), "manual fix\n").unwrap();
    let snapshot = git::snapshot(&project, git::CommitPurpose::ConflictSnapshot).unwrap();

    let mut task = harness
        .core
        .store
        .add_plan(
            &conversation,
            &[json!({
                "id": "manual",
                "title": "Manual",
                "goal": "Manual fix",
                "change_kind": "code",
                "kind": "implementation",
                "acceptance_criteria": [{"id": "C1", "text": "Fixed"}]
            })],
        )
        .unwrap()
        .remove(0);
    task.base = Some(base);
    task.result = Some(snapshot);
    task.round = 1;
    task.status = status::REVIEWING.into();
    harness.core.store.update_task(&task).unwrap();

    let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
    let verdict = review_verdict_for(&spec, true, "Manual snapshot verified");
    let owner = ParkedTask {
        id: task.id.clone(),
        round: task.round,
        generation: task.input_generation,
        prior_status: status::REVIEWING.into(),
    };
    for _ in 0..2 {
        harness
            .core
            .recover_manual_review(
                &conversation,
                &mut task,
                (&owner, Some(verdict.clone())),
                &Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        assert_eq!(task.status, status::NEEDS_USER);
        assert!(task.verdict.as_ref().is_some_and(|v| v["approved"] == true));
        let recorded = harness
            .core
            .store
            .events_since(&conversation, 0, 500)
            .unwrap()
            .into_iter()
            .filter(|event| event.payload["action"] == tasks::action::REVIEW_MANUAL_SNAPSHOT)
            .count();
        assert_eq!(recorded, 1);
    }
}

/// A proposed one-task draft awaiting its independent review.
fn drafted_plan(harness: &Harness) -> store::Task {
    let mut tasks = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[json!({
                "id": "draft",
                "title": "Draft",
                "goal": "Draft task",
                "change_kind": "none",
                "kind": "analysis",
                "acceptance_criteria": [{"id": "C1", "text": "Done"}]
            })],
        )
        .unwrap();
    let plan = tasks[0].plan_id.clone();
    let scope = harness
        .core
        .store
        .create_scope(&harness.conversation, "scope")
        .unwrap();
    harness
        .core
        .store
        .bind_plan_scope(&harness.conversation, &plan, &scope.id)
        .unwrap();
    harness
        .core
        .store
        .add_message(&harness.conversation, PLANNER_DRAFT, "# Plan\nDraft")
        .unwrap();
    tasks.remove(0)
}

/// Focused caller test: PlanReview recovery records the approval of the plan.
#[test]
fn parked_role_recovery_plan_review_result_approves_the_plan() {
    let harness = Harness::new(ProviderKind::Claude);
    let task = drafted_plan(&harness);
    let plan = task.plan_id.clone();

    let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
    let verdict = review_verdict_for(&spec, true, "Plan looks solid");
    harness
        .core
        .resume_proposal_review(
            &harness.conversation,
            &plan,
            Some(verdict),
            &AtomicBool::new(false),
        )
        .unwrap();

    assert!(
        harness
            .core
            .store
            .plan_review_approved(&harness.conversation, &plan)
            .unwrap()
    );
}

/// A plan review parked on a limit resumes its own session after a restart and
/// proposes the reviewed draft once.
#[test]
fn parked_role_recovery_plan_review_resumes_same_session_and_proposes_once() {
    let mut harness = Harness::with(
        ProviderKind::Claude,
        false,
        r#"
print(json.dumps({"type": "text", "part": {"text": json.dumps({"approved": True, "findings": []})}}))
sys.exit(0)
"#,
    );
    let plan = drafted_plan(&harness).plan_id;
    let reset_at = store::now_ms() + HOUR;
    let turn = park_turn(
        &harness,
        Some(&plan),
        &Parked {
            session: Some("plan-review-session-1".into()),
            reset_at_ms: Some(reset_at),
            continuation: Continuation::PlanReview { plan: plan.clone() },
            policy: ParkPolicy::Independent,
            inputs: retained_input(&harness),
            ..parked(PLAN_REVIEWER)
        },
    );

    harness.reopen(Startup::Resume);
    thread::sleep(Duration::from_millis(600));
    assert_eq!(harness.status(PLAN_REVIEWER), "parked");
    assert!(harness.prompts().is_empty(), "{:?}", harness.prompts());
    assert_eq!(harness.count("plan_proposed"), 0);

    harness.advance_to(reset_at + 500);
    until("the reviewed plan is proposed", || {
        harness.count("plan_proposed") == 1
    });
    until("no continuations remain owed", || harness.owed() == 0);

    assert!(
        harness
            .core
            .store
            .plan_review_approved(&harness.conversation, &plan)
            .unwrap()
    );
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, PLAN_REVIEWER),
        1
    );
    let review = harness.turn(PLAN_REVIEWER).unwrap();
    assert_eq!(review.id, turn);
    assert_eq!(review.session_id.as_deref(), Some("plan-review-session-1"));
    assert!(
        launched_resumes(&harness.core, &turn).contains(&"plan-review-session-1".to_owned()),
        "{:?}",
        launched_resumes(&harness.core, &turn)
    );
    assert_restored(&harness, &turn, PLAN_REVIEWER_TOOLS);

    harness.reopen(Startup::Resume);
    thread::sleep(Duration::from_millis(400));
    assert_eq!(harness.count("plan_proposed"), 1);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, PLAN_REVIEWER),
        1
    );
    stop(&harness);
}

/// Focused caller test: TaskReview recovery preserves exact round and generation.
#[test]
fn parked_role_recovery_task_reviewer_preserves_round_and_generation() {
    let harness = Harness::new(ProviderKind::Claude);
    let mut task = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[json!({
                "id": "reviewed",
                "title": "Reviewed",
                "goal": "Analyze",
                "change_kind": "none",
                "kind": "analysis",
                "acceptance_criteria": [{"id": "C1", "text": "Done"}]
            })],
        )
        .unwrap()
        .remove(0);
    harness.accept(&task.plan_id);

    let worker_role = format!("worker:{}", task.id);
    let worker_turn = harness
        .core
        .store
        .start_turn(
            &harness.conversation,
            &worker_role,
            "claude",
            0,
            Some(&task.plan_id),
        )
        .unwrap()
        .id;
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT OR REPLACE INTO turn_inputs(turn_id,generation) VALUES(?1,0)",
            [&worker_turn],
        )
        .unwrap();
    let completed = completed_json("Analysis report", "Done", "docs: analysis");
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
            params![&worker_turn, &completed],
        )
        .unwrap();
    harness
        .core
        .store
        .finish_turn(&worker_turn, store::TurnStatus::Done, None)
        .unwrap();

    task.round = 1;
    task.status = status::REVIEWING.into();
    task.report = Some("Analysis report".into());
    harness.core.store.update_task(&task).unwrap();

    let reviewer_role = format!("reviewer:{}", task.id);
    let turn = park_turn(
        &harness,
        Some(&task.plan_id),
        &Parked {
            session: Some("reviewer-session-1".into()),
            reset_at_ms: Some(store::now_ms() + HOUR),
            continuation: Continuation::TaskReview {
                task: task.id.clone(),
                round: 1,
            },
            policy: ParkPolicy::TaskRound {
                task: task.id.clone(),
                round: 1,
            },
            ..parked(&reviewer_role)
        },
    );

    let parked_turn = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
    let verdict = review_verdict_for(&spec, true, "Approved in round 1");
    harness
        .core
        .recover_task_execution(
            &harness.conversation,
            &mut task,
            &parked_turn,
            verdict,
            &AtomicBool::new(false),
        )
        .unwrap();

    let saved = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(saved.status, status::APPROVED);
    assert_eq!(saved.round, 1, "reviewer recovery must preserve round 1");
    assert_eq!(saved.input_generation, 0);

    let turns = |role: &str| count_turns(&harness.core, &harness.conversation, role);
    let before = (turns(&worker_role), turns(&reviewer_role));
    task = saved;
    task.status = status::REVIEWING.into();
    harness.core.store.update_task(&task).unwrap();
    harness
        .core
        .recover_task_execution(
            &harness.conversation,
            &mut task,
            &parked_turn,
            review_verdict_for(&spec, true, "Approved in round 1"),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!((task.status.as_str(), task.round), (status::APPROVED, 1));
    assert_eq!((turns(&worker_role), turns(&reviewer_role)), before);
}

/// The daemon stops while the reviewer of an unapplied worker result is parked:
/// only the reviewer's park goes on, and the worker result is not taken twice.
#[test]
fn parked_role_recovery_restarts_only_the_parked_reviewer_of_a_settled_worker() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let mut task = harness.accepted_task();
    task.round = 1;
    task.status = status::WORKING.into();
    harness.core.store.update_task(&task).unwrap();
    let round = |role: &str| Parked {
        session: Some(format!("{role}-session")),
        policy: ParkPolicy::TaskRound {
            task: task.id.clone(),
            round: 1,
        },
        ..parked(&format!("{role}:{}", task.id))
    };
    let worker = Parked {
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 1,
        },
        ..round("worker")
    };
    let worker_turn = park_turn(&harness, Some(&task.plan_id), &worker);
    let result = json!({"type":"completed","report":"Listed","summary":"Listed",
        "commit_message":"docs: list inputs"});
    settle_with(&harness, &worker_turn, &result);
    task.status = status::REVIEWING.into();
    task.report = Some("Listed".into());
    harness.core.store.update_task(&task).unwrap();
    let reviewer = Parked {
        continuation: Continuation::TaskReview {
            task: task.id.clone(),
            round: 1,
        },
        ..round("reviewer")
    };
    let reviewer_turn = park_turn(&harness, Some(&task.plan_id), &reviewer);
    let reset = reviewer.reset_at_ms.unwrap();

    harness.reopen(Startup::Resume);
    std::thread::sleep(Duration::from_millis(600));
    assert!(harness.prompts().is_empty(), "{:?}", harness.prompts());
    harness.advance_to(reset + 500);
    until("the task is approved", || {
        let saved = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
        saved.status == status::APPROVED
    });
    until("no continuations are owed", || harness.owed() == 0);
    assert_eq!(harness.prompts(), [(reviewer_turn, true)]);
    for role in [&worker.role, &reviewer.role] {
        assert_eq!(
            count_turns(&harness.core, &harness.conversation, role),
            1,
            "{role}"
        );
    }
    let failures = recovery_failures(&harness);
    assert!(failures.is_empty(), "{failures:?}");
    stop(&harness);
}

/// An audit the user asked for records its audit after a restart, once, and
/// publishes no plan report.
#[test]
fn parked_role_recovery_records_a_requested_audit_once() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let mail = harness.queue_mail(AUDITOR);
    let mut task = harness.accepted_task();
    task.status = status::APPROVED.into();
    task.report = Some("worker report".into());
    harness.core.store.update_task(&task).unwrap();
    let record = Parked {
        inbox: vec![mail],
        policy: ParkPolicy::Independent,
        continuation: Continuation::Audit {
            plan: task.plan_id.clone(),
        },
        ..parked(AUDITOR)
    };
    let turn = park_turn(&harness, Some(&task.plan_id), &record);
    settle_with(&harness, &turn, &approval("audited"));
    for _ in 0..2 {
        harness.reopen(Startup::Resume);
        until("no continuations are owed", || harness.owed() == 0);
        until("idle", || !harness.core.busy());
        assert_eq!(harness.count("audit"), 1);
        assert_eq!(harness.count("plan_report_published"), 0);
        let audit = harness.core.store.latest_audit_event(&harness.conversation);
        assert_eq!(audit.unwrap().unwrap().payload["approved"], true);
    }
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, AUDITOR),
        1
    );
    stop(&harness);
}

/// A repair or manual review parks under the task role it borrows and keeps
/// its own continuation.
#[test]
fn parked_role_recovery_keeps_the_callers_continuation() {
    for (caller, role) in [
        (TurnCaller::IntegrationRepair, "worker"),
        (TurnCaller::ManualReview, "reviewer"),
    ] {
        let harness = Harness::new(ProviderKind::Claude);
        harness.refuse(1, &reset_line());
        let task = harness.accepted_task();
        let role = format!("{role}:{}", task.id);
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let (core, conversation) = (harness.core.clone(), harness.conversation.clone());
            let (role, cancel, task) = (role.clone(), cancel.clone(), task.clone());
            let profile = harness
                .config
                .resolve(WorkKind::Orchestration, RoleKind::Orchestrator);
            let cwd = harness.directory.path().to_path_buf();
            std::thread::spawn(move || {
                let setup = TurnSetup {
                    session_policy: SessionPolicy::TaskRound {
                        task: task.id.clone(),
                        round: 1,
                    },
                    conversation: &conversation,
                    plan_id: Some(task.plan_id.clone()),
                    role,
                    profile,
                    cwd,
                    add_dirs: vec![],
                    upto_message: 0,
                    recovery_origin: None,
                    assignment: None,
                    review_generation: None,
                };
                core.turn_as(caller, setup, &cancel, |_, _| {
                    Ok("Synthetic assignment".into())
                })
                .unwrap()
            })
        };
        let turn = harness.wait_parked(&role);
        let parked = harness.core.store.parked_turn(&turn).unwrap().unwrap();
        assert!(
            matches!(
                (caller, &parked.continuation),
                (TurnCaller::IntegrationRepair, Continuation::IntegrationRepair { task: id, .. })
                    | (TurnCaller::ManualReview, Continuation::ManualReview { task: id, .. })
                    if *id == task.id
            ),
            "{:?}",
            parked.continuation
        );
        cancel.store(true, Ordering::SeqCst);
        until("the turn ends", || thread.is_finished());
        assert_eq!(thread.join().unwrap(), None);
        stop(&harness);
    }
}

/// A planning consultation resumes its own independent session and leaves its
/// report on its turn, where the planner reads it.
#[test]
fn parked_role_recovery_resumes_an_independent_planning_consultation() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let role = "planning-research:consulted";
    let record = Parked {
        session: Some("consultation-session".into()),
        policy: ParkPolicy::Independent,
        continuation: Continuation::Consultation {
            consultation: role.into(),
        },
        ..parked(role)
    };
    let turn = park_turn(&harness, None, &record);
    harness.reopen(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 500);
    until("the consultation settles", || {
        harness.core.store.park_receipt(&turn).unwrap().is_some()
    });
    until("no continuations are owed", || harness.owed() == 0);
    let answer = harness
        .core
        .store
        .turn_final_answer(&harness.conversation, &turn)
        .unwrap();
    assert!(answer.is_some_and(|answer| answer.contains("double answer")));
    assert_eq!(harness.prompts(), [(turn.clone(), true)]);
    assert!(launched_resumes(&harness.core, &turn).contains(&"consultation-session".to_owned()));
    assert_eq!(count_turns(&harness.core, &harness.conversation, role), 1);
    stop(&harness);
}

/// A recovered review of a plan revision goes back to the revision that asked
/// for it, which applies it once without a second review.
#[test]
fn parked_role_recovery_applies_a_reviewed_plan_revision_once() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let task = harness.accepted_task();
    let added = json!({
        "id": "added",
        "title": "Added",
        "goal": "List more inputs",
        "change_kind": "none",
        "kind": "analysis",
        "acceptance_criteria": [{"id": "C1", "text": "Done"}]
    });
    let revision = PlanRevision {
        plan: task.plan_id.clone(),
        base_revision: harness.core.store.plan_revision(&task.plan_id).unwrap(),
        reason: "one more input".into(),
        scope: None,
        tasks: vec![serde_json::from_value(added).unwrap()],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: vec![],
    };
    harness
        .core
        .store
        .reserve_revision_job(&harness.conversation, "revision-key", &revision)
        .unwrap();
    let record = Parked {
        continuation: Continuation::PlanReview {
            plan: task.plan_id.clone(),
        },
        ..parked(PLAN_REVIEWER)
    };
    let turn = park_turn(&harness, Some(&task.plan_id), &record);
    settle_with(&harness, &turn, &approval("the revision is sound"));

    harness.reopen(Startup::Resume);
    until("the revision applies", || {
        let tasks = harness.core.store.plan(&task.plan_id).unwrap();
        tasks.iter().any(|task| task.spec["id"] == "added")
    });
    until("no continuations are owed", || harness.owed() == 0);
    assert_eq!(
        count_turns(&harness.core, &harness.conversation, PLAN_REVIEWER),
        1
    );
    assert_eq!(
        harness.core.store.plan_revision(&task.plan_id).unwrap(),
        revision.base_revision + 1
    );
    stop(&harness);
}
