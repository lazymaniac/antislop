use super::*;
use crate::lean::daemon::ConversationRequest;
use crate::lean::store::{ApprovalRequest, Mail, Turn, WorkflowAssignment};
use crate::lean::turn_result::TurnResult;
use crate::lean::{
    AUDITOR, PLAN_REVIEWER, RecoveryAction, Startup, Task, TaskRecoveryRequest, TurnStatus, git,
};
use rusqlite::params;

mod failures;
mod payloads;
pub(super) mod superseded;
mod superseded_reviews;

pub(super) fn restart(fixture: Fixture) -> Fixture {
    let Fixture {
        directory,
        core,
        conversation,
    } = fixture;
    wait_for("the stopped core did not settle", || {
        Arc::strong_count(&core) == 1
    });
    drop(core);
    let root = directory.path().canonicalize().unwrap();
    std::fs::remove_file(root.join("state/stopped")).unwrap();
    let core = Core::open_with(&root.join("state"), config(&root), Startup::Hold).unwrap();
    Fixture {
        directory,
        core,
        conversation,
    }
}

pub(super) fn continue_session(fixture: &Fixture) {
    let project = fixture.directory.path().join("project");
    handle(
        &fixture.core,
        &project,
        &fixture.directory.path().join("antislop.toml"),
        Request::Conversation(ConversationRequest::Pause {
            conversation: fixture.conversation.clone(),
            paused: false,
        }),
        None,
    )
    .unwrap();
}

pub(super) fn root(fixture: &Fixture) -> PathBuf {
    fixture.directory.path().canonicalize().unwrap()
}

/// Makes the project a git repository holding one source file.
fn commit_source(fixture: &Fixture) -> String {
    let project = root(fixture).join("project");
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(project.join("source.txt"), "base\n").unwrap();
    git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap()
}

fn launches(fixture: &Fixture) -> Vec<String> {
    std::fs::read_to_string(root(fixture).join("launches"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn release(fixture: &Fixture) {
    std::fs::write(root(fixture).join("release"), "").unwrap();
}

fn wait_entered(fixture: &Fixture, launched: usize) {
    wait_for("the reviewer did not start", || {
        launches(fixture).len() > launched
    });
}

pub(super) fn settled(fixture: &Fixture) {
    wait_for("work did not settle", || !fixture.core.busy());
}

pub(super) fn events(fixture: &Fixture, kind: &str) -> Vec<Value> {
    fixture
        .core
        .store
        .events_since(&fixture.conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == kind)
        .map(|event| event.payload)
        .collect()
}

pub(super) fn notices(fixture: &Fixture, text: &str) -> usize {
    events(fixture, "notice")
        .iter()
        .filter(|notice| {
            notice["text"]
                .as_str()
                .is_some_and(|told| told.contains(text))
        })
        .count()
}

fn turns_run(fixture: &Fixture, role: &str) -> usize {
    events(fixture, "turn_started")
        .iter()
        .filter(|turn| {
            turn["role"]
                .as_str()
                .is_some_and(|run| run.starts_with(role))
        })
        .count()
}

fn continued_turns(fixture: &Fixture) -> i64 {
    fixture
        .core
        .store
        .db()
        .query_row(
            "SELECT COUNT(*) FROM turns WHERE recovery_origin IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn claims(fixture: &Fixture) -> Vec<String> {
    fixture
        .core
        .store
        .pending_interruption_claims(&fixture.conversation)
        .unwrap()
        .into_iter()
        .map(|claim| claim.owner_kind)
        .collect()
}

fn stop_in_review(fixture: Fixture, begin: impl FnOnce(&Fixture) -> Option<Run>) -> Fixture {
    let run = begin(&fixture);
    wait_entered(&fixture, 0);
    force_stop(&fixture);
    if let Some(worker) = run.and_then(|mut run| run.worker.take()) {
        worker.join().unwrap();
    }
    wait_for("stopped work did not settle", || !fixture.core.busy());
    restart(fixture)
}

fn record_running_session(fixture: &Fixture) -> String {
    wait_entered(fixture, 0);
    let store = &fixture.core.store;
    let turn: String = store
        .db()
        .query_row("SELECT id FROM turns WHERE status='running'", [], |row| {
            row.get(0)
        })
        .unwrap();
    store.set_session(&turn, "review").unwrap();
    turn
}

fn held_proposal() -> Fixture {
    let fixture = fixture(Team::NoQualityGates);
    let cancel = Arc::new(AtomicBool::new(false));
    let fixture = stop_in_review(fixture, |fixture| {
        Some(start(fixture, Workflow::Proposal, &cancel))
    });
    assert!(fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(launches(&fixture).len(), 1, "held work must not run");
    fixture
}

fn proposed_plan(fixture: &Fixture) -> String {
    fixture
        .core
        .store
        .latest_plan(&fixture.conversation)
        .unwrap()[0]
        .plan_id
        .clone()
}

#[test]
fn a_held_proposal_review_runs_again_on_the_same_plan() {
    let fixture = held_proposal();
    let plan = proposed_plan(&fixture);
    release(&fixture);
    continue_session(&fixture);
    wait_for("the plan was not published", || {
        !events(&fixture, "plan_proposed").is_empty()
    });
    settled(&fixture);
    continue_session(&fixture);
    settled(&fixture);

    assert_eq!(launches(&fixture), ["fresh", "fresh"]);
    assert_eq!(
        notices(&fixture, "no provider session identifier was recorded"),
        1
    );
    let published = events(&fixture, "plan_proposed");
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0]["plan"], plan.as_str());
    assert_eq!(published[0]["review"]["approved"], true);
    assert_eq!(proposed_plan(&fixture), plan);
    assert!(events(&fixture, "plan_rejected").is_empty());
    let store = &fixture.core.store;
    assert_eq!(store.accepted_plan(&fixture.conversation).unwrap(), None);
    let tasks = store.plan(&plan).unwrap();
    assert!(tasks.iter().all(|task| task.status == "proposed"));
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_held_proposal_follows_what_happened_to_its_plan() {
    let fixture = held_proposal();
    fixture.core.cancel(&fixture.conversation);
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(launches(&fixture).len(), 1);
    assert!(events(&fixture, "plan_proposed").is_empty());
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));

    let fixture = held_proposal();
    fixture
        .core
        .store
        .add_plan(&fixture.conversation, &[contract("Replace")])
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(launches(&fixture).len(), 1);
    assert_eq!(notices(&fixture, "the proposed plan was replaced"), 1);
    assert!(events(&fixture, "plan_proposed").is_empty());
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));

    let fixture = held_proposal();
    let plan = proposed_plan(&fixture);
    fixture
        .core
        .store
        .db()
        .execute(
            "UPDATE tasks SET spec=json_set(spec,'$.goal','Inspect again') WHERE plan_id=?1",
            [&plan],
        )
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the changed plan was not published", || {
        !events(&fixture, "plan_proposed").is_empty()
    });
    settled(&fixture);
    assert_eq!(notices(&fixture, "the plan's tasks changed"), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

fn recorded_verdict() -> TurnResult {
    serde_json::from_value(json!({
        "type":"review","report":"checked","verdict":{"approved":true,"findings":[]}
    }))
    .unwrap()
}

fn stop_after_verdict(
    fixture: Fixture,
    role: &str,
    plan: Option<&str>,
    assignment: WorkflowAssignment,
) -> (Fixture, Turn) {
    let turn = fixture
        .core
        .store
        .start_turn_with_assignment(
            &fixture.conversation,
            role,
            "codex",
            0,
            plan,
            Some(assignment),
            None,
        )
        .unwrap();
    fixture
        .core
        .store
        .save_turn_result(&turn.id, &recorded_verdict())
        .unwrap();
    force_stop(&fixture);
    (restart(fixture), turn)
}

#[test]
fn a_recorded_proposal_verdict_is_published_without_another_review() {
    let fixture = fixture(Team::NoQualityGates);
    let store = &fixture.core.store;
    let task = store
        .add_plan(&fixture.conversation, &[contract("Inspect")])
        .unwrap()
        .remove(0);
    let scope = store
        .create_scope(&fixture.conversation, "Inspect the project")
        .unwrap();
    store
        .bind_plan_scope(&fixture.conversation, &task.plan_id, &scope.id)
        .unwrap();
    let assignment = WorkflowAssignment {
        owner_kind: "proposal".into(),
        owner_id: task.plan_id.clone(),
        payload: Some(
            json!({"plan":task.plan_id,"specs":[task.spec],"text":"# Plan","addressed":[]})
                .to_string(),
        ),
        request_key: None,
        binding: None,
    };
    let (fixture, _) = stop_after_verdict(fixture, PLAN_REVIEWER, Some(&task.plan_id), assignment);
    for _ in 0..2 {
        continue_session(&fixture);
        settled(&fixture);
    }
    let published = events(&fixture, "plan_proposed");
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0]["review"]["approved"], true);
    assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 0);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

fn record_verdict_of(fixture: &Fixture, kind: &str) {
    let origin = fixture
        .core
        .store
        .pending_interruption_claims(&fixture.conversation)
        .unwrap()
        .into_iter()
        .find(|claim| claim.owner_kind == kind)
        .and_then(|claim| claim.origin_turn_id)
        .unwrap();
    fixture
        .core
        .store
        .db()
        .execute(
            "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
            params![origin, serde_json::to_string(&recorded_verdict()).unwrap()],
        )
        .unwrap();
}

pub(super) fn confirm_interview(fixture: &Fixture) {
    let store = &fixture.core.store;
    let message = store
        .add_message(&fixture.conversation, "user", "Inspect the project")
        .unwrap();
    store
        .interview_summary(&fixture.conversation, &message.text, message.seq)
        .unwrap();
    store.confirm_scope_for_test(&fixture.conversation);
}

fn held_revision() -> (Fixture, String, String) {
    let fixture = fixture(Team::NoQualityGates);
    confirm_interview(&fixture);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut ids = None;
    let fixture = stop_in_review(fixture, |fixture| {
        let run = start(fixture, Workflow::Revision, &cancel);
        ids = Some((run.plan.clone(), run.revision.clone().unwrap()));
        let store = &fixture.core.store;
        let asked = store
            .start_turn(&fixture.conversation, "orchestrator", "codex", 0, None)
            .unwrap();
        store
            .finish_turn(&asked.id, TurnStatus::Done, None)
            .unwrap();
        store
            .db()
            .execute(
                "INSERT INTO agent_questions(id,conversation_id,turn_id,request_key,question,state)
                 VALUES('open',?1,?2,'k','Which?','awaiting_user')",
                params![fixture.conversation, asked.id],
            )
            .unwrap();
        Some(run)
    });
    let (plan, request) = ids.unwrap();
    (fixture, plan, request)
}

fn question_state(fixture: &Fixture) -> String {
    fixture
        .core
        .store
        .db()
        .query_row(
            "SELECT state FROM agent_questions WHERE id='open'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn job_state(fixture: &Fixture, request: &str) -> Value {
    fixture.core.store.revision_job(request).unwrap()
}

#[test]
fn a_recorded_revision_verdict_is_applied_without_another_review() {
    let (fixture, plan, request) = held_revision();
    record_verdict_of(&fixture, "revision_job");
    release(&fixture);
    continue_session(&fixture);
    wait_for("the revision was not applied", || {
        job_state(&fixture, &request)["state"] == "applied"
    });
    continue_session(&fixture);
    let store = &fixture.core.store;
    assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 1);
    assert_eq!(store.plan_revision(&plan).unwrap(), 1);
    assert_eq!(store.retained_revision(&request).unwrap().0, "key");
    assert_eq!(question_state(&fixture), "awaiting_user");
    assert!(
        !claims(&fixture).contains(&"revision_job".into()),
        "{:?}",
        claims(&fixture)
    );
}

#[test]
fn a_held_revision_of_a_graph_that_moved_on_says_so() {
    let (fixture, plan, request) = held_revision();
    let newer = serde_json::from_value(json!({
        "plan": plan, "base_revision": 0, "reason": "the user's own edit",
        "tasks": [contract("Inspect the daemon")], "retire": [],
    }))
    .unwrap();
    fixture
        .core
        .apply_user_revision(&fixture.conversation, "edit", newer, false)
        .unwrap();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the stale revision was not concluded", || {
        job_state(&fixture, &request)["state"] == "rejected"
    });
    assert_eq!(
        job_state(&fixture, &request)["error"],
        "stale plan revision"
    );
    assert_eq!(notices(&fixture, "stale plan revision"), 1);
    assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 1);
    assert_eq!(question_state(&fixture), "awaiting_user");
    assert!(
        !claims(&fixture).contains(&"revision_job".into()),
        "{:?}",
        claims(&fixture)
    );
}

fn written_change(fixture: &Fixture) -> Task {
    let project = root(fixture).join("project");
    let base = commit_source(fixture);
    std::fs::write(project.join("source.txt"), "changed\n").unwrap();
    let result = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let mut spec = contract("Change the source");
    spec["kind"] = json!("implementation");
    spec["change_kind"] = json!("code");
    let store = &fixture.core.store;
    let mut task = store
        .add_plan(&fixture.conversation, &[spec])
        .unwrap()
        .remove(0);
    task.status = "needs_user".into();
    task.base = Some(base);
    task.result = Some(result);
    store.update_task(&task).unwrap();
    task
}

fn held_code_review() -> (Fixture, Task, String) {
    let fixture = fixture(Team::NoQualityGates);
    let task = written_change(&fixture);
    let mut approval = String::new();
    let fixture = stop_in_review(fixture, |fixture| {
        fixture
            .core
            .review_change(&fixture.conversation, &task.plan_id, "t1")
            .unwrap();
        let turn = record_running_session(fixture);
        approval = fixture
            .core
            .store
            .open_approval(
                &fixture.conversation,
                &ApprovalRequest {
                    turn: &turn,
                    role: "code-review",
                    provider: "codex",
                    kind: "command",
                    summary: "run the tests",
                    options: &json!(["allow", "deny"]),
                    fingerprint: "tests",
                    decider: "user",
                },
            )
            .unwrap();
        None
    });
    (fixture, task, approval)
}

fn finished_code_reviews(fixture: &Fixture) -> Vec<Value> {
    events(fixture, "code_review")
        .into_iter()
        .filter(|event| event["status"] == "done")
        .collect()
}

#[test]
fn a_held_code_review_finishes_once_and_the_next_request_is_independent() {
    let (fixture, task, approval) = held_code_review();
    assert!(finished_code_reviews(&fixture).is_empty());
    release(&fixture);
    continue_session(&fixture);
    wait_for("the code review did not finish", || {
        !finished_code_reviews(&fixture).is_empty()
    });
    settled(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(finished_code_reviews(&fixture).len(), 1);
    assert_eq!(launches(&fixture)[..2], ["fresh", "resumed"]);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    let (state, choice, _) = fixture.core.store.approval_state(&approval).unwrap();
    assert_eq!((state.as_str(), choice), ("closed", None));

    let launched = launches(&fixture).len();
    fixture
        .core
        .review_change(&fixture.conversation, &task.plan_id, "t1")
        .unwrap();
    wait_for("the second review did not finish", || {
        finished_code_reviews(&fixture).len() == 2
    });
    settled(&fixture);
    assert_eq!(launches(&fixture)[launched], "fresh");
}

#[test]
fn a_held_code_review_starts_over_when_its_change_moved() {
    let (fixture, task, _) = held_code_review();
    let project = root(&fixture).join("project");
    std::fs::write(project.join("source.txt"), "changed again\n").unwrap();
    let mut moved = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    moved.result = Some(git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap());
    fixture.core.store.update_task(&moved).unwrap();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the code review did not finish", || {
        !finished_code_reviews(&fixture).is_empty()
    });
    settled(&fixture);
    assert_eq!(
        notices(
            &fixture,
            "the change, task contract or review comments changed"
        ),
        1
    );
    assert_eq!(launches(&fixture)[..2], ["fresh", "fresh"]);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_code_review_is_published_without_another_review() {
    let (fixture, _, _) = held_code_review();
    record_verdict_of(&fixture, "code_review");
    release(&fixture);
    continue_session(&fixture);
    wait_for("the code review was not published", || {
        !finished_code_reviews(&fixture).is_empty()
    });
    settled(&fixture);
    assert_eq!(turns_run(&fixture, "code-review:"), 1);
    assert_eq!(finished_code_reviews(&fixture).len(), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_code_review_that_cannot_be_published_is_kept() {
    for refused in [
        "events WHEN NEW.kind='code_review' AND json_extract(NEW.payload,'$.status')='done'",
        "messages WHEN NEW.author='code-review'",
    ] {
        keeps_an_unpublished_code_review(refused);
    }
}

fn keeps_an_unpublished_code_review(refused: &str) {
    let (fixture, _, _) = held_code_review();
    let execute = |sql: &str| fixture.core.store.db().execute_batch(sql).unwrap();
    record_verdict_of(&fixture, "code_review");
    release(&fixture);
    execute(&format!(
        "CREATE TRIGGER refuse BEFORE INSERT ON {refused}
         BEGIN SELECT RAISE(ABORT,'publication refused'); END"
    ));
    continue_session(&fixture);
    wait_for("the failed publication was not reported", || {
        notices(&fixture, "could not store the code review") == 1
    });
    settled(&fixture);
    assert_eq!(notices(&fixture, "code review of task t1"), 1);
    assert!(claims(&fixture).contains(&"code_review".into()));
    assert!(finished_code_reviews(&fixture).is_empty());

    execute("DROP TRIGGER refuse");
    continue_session(&fixture);
    wait_for("the code review was not published", || {
        !finished_code_reviews(&fixture).is_empty()
    });
    settled(&fixture);
    assert_eq!(turns_run(&fixture, "code-review:"), 1);
    assert_eq!(finished_code_reviews(&fixture).len(), 1);
    assert_eq!(review_messages(&fixture), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

fn review_messages(fixture: &Fixture) -> i64 {
    fixture
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM messages WHERE conversation_id=?1 AND author='code-review'",
            [&fixture.conversation],
            |row| row.get(0),
        )
        .unwrap()
}

fn request_review(fixture: &Fixture, role: &str, text: &str) {
    fixture
        .core
        .store
        .add_mail(
            &fixture.conversation,
            role,
            &Mail {
                id: 0,
                sender: "user".into(),
                recipient: role.into(),
                kind: "request".into(),
                text: text.into(),
                created_ms: 0,
                delivered_turn: None,
                delivered_ms: None,
                state: "queued".into(),
            },
        )
        .unwrap();
}

fn requests(fixture: &Fixture, role: &str) -> Vec<Value> {
    fixture
        .core
        .pending_review_requests(&fixture.conversation, role)
        .unwrap()
}

#[test]
fn a_held_queued_review_consumes_its_request_once() {
    for superseded in [false, true] {
        let fixture = fixture(Team::NoQualityGates);
        let fixture = stop_in_review(fixture, |fixture| {
            request_review(fixture, PLAN_REVIEWER, "Check the approach");
            fixture
                .core
                .resume_agent_reviews(&fixture.conversation)
                .unwrap();
            record_running_session(fixture);
            None
        });
        if superseded {
            request_review(&fixture, PLAN_REVIEWER, "Check the risks too");
        }
        release(&fixture);
        continue_session(&fixture);
        let pending = || {
            fixture
                .core
                .store
                .pending_mail(&fixture.conversation, PLAN_REVIEWER)
                .unwrap()
        };
        wait_for("the request was not consumed", || pending().is_empty());
        settled(&fixture);
        continue_session(&fixture);
        settled(&fixture);
        assert_eq!(turns_run(&fixture, PLAN_REVIEWER), 2);
        assert_eq!(launches(&fixture)[..2], ["fresh", "resumed"]);
        assert_eq!(continued_turns(&fixture), i64::from(!superseded));
        assert_eq!(
            notices(&fixture, "for the current request"),
            usize::from(superseded)
        );
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

fn audited_plan(fixture: &Fixture) -> String {
    let store = &fixture.core.store;
    let task = store
        .add_plan(&fixture.conversation, &[contract("Inspect")])
        .unwrap()
        .remove(0);
    let scope = store
        .create_scope(&fixture.conversation, "Inspect the project")
        .unwrap();
    store
        .bind_plan_scope(&fixture.conversation, &task.plan_id, &scope.id)
        .unwrap();
    store
        .set_plan_status(&task.plan_id, "proposed", "approved")
        .unwrap();
    task.plan_id
}

fn recorded_audit() -> (Fixture, String) {
    recorded_audit_answering(&[])
}

fn recorded_audit_answering(asked: &[&str]) -> (Fixture, String) {
    let fixture = fixture(Team::SmallChange);
    let plan = audited_plan(&fixture);
    for text in asked {
        request_review(&fixture, AUDITOR, text);
    }
    let binding = fixture
        .core
        .final_audit_binding(&fixture.conversation, &plan)
        .unwrap();
    let assignment = WorkflowAssignment {
        owner_kind: "queued_audit".into(),
        owner_id: plan.clone(),
        payload: Some(json!({"requests": requests(&fixture, AUDITOR)}).to_string()),
        request_key: None,
        binding: Some(binding),
    };
    let (fixture, _) = stop_after_verdict(fixture, AUDITOR, Some(&plan), assignment);
    (fixture, plan)
}

#[test]
fn a_recorded_requested_audit_is_published_without_another_review() {
    let (fixture, _) = recorded_audit();
    for _ in 0..2 {
        continue_session(&fixture);
        settled(&fixture);
    }
    let audits = events(&fixture, "audit");
    assert_eq!(audits.len(), 1, "{audits:?}");
    assert_eq!(audits[0]["approved"], true);
    assert_eq!(turns_run(&fixture, AUDITOR), 0);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_published_audit_whose_claim_was_left_pending_is_not_published_again() {
    let (fixture, plan) = recorded_audit();
    fixture
        .core
        .store
        .append_event(
            &fixture.conversation,
            None,
            Some(&plan),
            "audit",
            &json!({"approved":true}),
        )
        .unwrap();
    force_stop(&fixture);
    let fixture = restart(fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_audit_that_cannot_be_published_is_retired() {
    let (fixture, _) = recorded_audit();
    fixture
        .core
        .select_rigor(&fixture.conversation, Team::NoQualityGates, "no audit")
        .unwrap();
    continue_session(&fixture);
    settled(&fixture);
    assert!(events(&fixture, "audit").is_empty());
    assert_eq!(notices(&fixture, "runs no quality gates"), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

fn held_audit() -> (Fixture, String) {
    let fixture = fixture(Team::SmallChange);
    let plan = audited_plan(&fixture);
    let fixture = stop_in_review(fixture, |fixture| {
        request_review(fixture, AUDITOR, "Audit the result");
        fixture
            .core
            .resume_agent_reviews(&fixture.conversation)
            .unwrap();
        record_running_session(fixture);
        None
    });
    (fixture, plan)
}

#[test]
fn a_held_requested_audit_continues_only_for_its_unchanged_scope() {
    for moved in [false, true] {
        let (fixture, plan) = held_audit();
        if moved {
            fixture
                .core
                .store
                .db()
                .execute(
                    "UPDATE tasks SET spec=json_set(spec,'$.goal','Inspect again') WHERE plan_id=?1",
                    [&plan],
                )
                .unwrap();
        }
        release(&fixture);
        continue_session(&fixture);
        wait_for("the audit was not published", || {
            !events(&fixture, "audit").is_empty()
        });
        settled(&fixture);
        let continued = if moved { "fresh" } else { "resumed" };
        assert_eq!(launches(&fixture), ["fresh", continued]);
        assert_eq!(events(&fixture, "audit").len(), 1);
        assert_eq!(
            notices(&fixture, "since the interrupted audit started"),
            usize::from(moved)
        );
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

#[test]
fn an_interrupted_audit_of_a_replaced_plan_is_retired() {
    let (fixture, plan) = held_audit();
    let newer = audited_plan(&fixture);
    release(&fixture);
    continue_session(&fixture);
    wait_for("the newer plan was not audited", || {
        !events(&fixture, "audit").is_empty()
    });
    settled(&fixture);
    assert_eq!(events(&fixture, "audit")[0]["plan"], newer.as_str());
    let named = format!("(requested audit of plan {plan}): the audited plan was replaced");
    assert_eq!(notices(&fixture, &named), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    force_stop(&fixture);
    let fixture = restart(fixture);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_audit_answers_only_the_requests_it_was_made_for() {
    for asked_again in [false, true] {
        let (fixture, _) = recorded_audit_answering(&["Audit the result"]);
        if asked_again {
            request_review(&fixture, AUDITOR, "Audit the security of the result");
        }
        release(&fixture);
        for _ in 0..2 {
            continue_session(&fixture);
            settled(&fixture);
        }
        let audits = 1 + usize::from(asked_again);
        assert_eq!(events(&fixture, "audit").len(), audits);
        assert_eq!(turns_run(&fixture, AUDITOR), usize::from(asked_again));
        assert_eq!(launches(&fixture), vec!["fresh"; audits - 1]);
        assert!(requests(&fixture, AUDITOR).is_empty());
        assert_eq!(notices(&fixture, "did not consume"), 0);
        assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    }
}

#[test]
fn an_interrupted_audit_starts_over_for_a_newer_request() {
    let (fixture, _) = held_audit();
    request_review(&fixture, AUDITOR, "Also audit the security of the result");
    release(&fixture);
    continue_session(&fixture);
    wait_for("the audit was not published", || {
        !events(&fixture, "audit").is_empty()
    });
    settled(&fixture);
    assert_eq!(launches(&fixture), ["fresh", "fresh"]);
    assert_eq!(continued_turns(&fixture), 0);
    assert_eq!(events(&fixture, "audit").len(), 1);
    assert_eq!(notices(&fixture, "a new audit was requested"), 1);
    assert!(requests(&fixture, AUDITOR).is_empty());
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_requested_plan_review_is_not_run_again() {
    let fixture = fixture(Team::NoQualityGates);
    request_review(&fixture, PLAN_REVIEWER, "Check the approach");
    let conversation = fixture.conversation.clone();
    let assignment = WorkflowAssignment {
        owner_kind: "queued_review".into(),
        owner_id: conversation,
        payload: Some(json!({"requests": requests(&fixture, PLAN_REVIEWER)}).to_string()),
        request_key: None,
        binding: None,
    };
    let (fixture, _) = stop_after_verdict(fixture, PLAN_REVIEWER, None, assignment);
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert!(requests(&fixture, PLAN_REVIEWER).is_empty());
    assert!(launches(&fixture).is_empty());
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

fn manual_review_request(fixture: &Fixture, task: &Task) -> TaskRecoveryRequest {
    std::fs::write(root(fixture).join("project/source.txt"), "fixed by hand\n").unwrap();
    TaskRecoveryRequest {
        conversation: fixture.conversation.clone(),
        plan: task.plan_id.clone(),
        task: "t1".into(),
        action: RecoveryAction::ReviewManualSnapshot,
        consent_files: None,
        freshness_token: fixture
            .core
            .task_freshness_token(&fixture.conversation, &task.plan_id, &task.id)
            .unwrap(),
        message: None,
    }
}

fn held_manual_review() -> (Fixture, Task, String) {
    let fixture = fixture(Team::NoQualityGates);
    let task = written_change(&fixture);
    let project = root(&fixture).join("project");
    let head = git::head(&project).unwrap();
    let request = manual_review_request(&fixture, &task);
    let fixture = stop_in_review(fixture, |fixture| {
        let core = fixture.core.clone();
        let worker = std::thread::spawn(move || {
            let _ = core.recover_task(request);
        });
        Some(Run {
            plan: String::new(),
            revision: None,
            worker: Some(worker),
        })
    });
    (fixture, task, head)
}

#[test]
fn a_held_manual_review_of_a_task_that_moved_on_is_retired() {
    let (fixture, task, _) = held_manual_review();
    let mut moved = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    moved.status = "skipped".into();
    fixture.core.store.update_task(&moved).unwrap();
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert_eq!(launches(&fixture).len(), 1);
    let named = "Retired an interrupted review (manual snapshot review of task t1): ";
    assert_eq!(notices(&fixture, named), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn an_interrupted_manual_review_stays_the_users_and_waits_for_consent() {
    let (fixture, task, head) = held_manual_review();
    let project = root(&fixture).join("project");
    let current = |fixture: &Fixture| fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    let held = current(&fixture);
    assert_eq!(held.status, "needs_user", "{held:?}");

    release(&fixture);
    continue_session(&fixture);
    wait_for("the manual review did not finish", || {
        !events(&fixture, "task_recovery").is_empty()
    });
    settled(&fixture);
    let reviewed = current(&fixture);
    assert_eq!(reviewed.status, "needs_user");
    assert_eq!(reviewed.round, held.round);
    assert_eq!(reviewed.verdict.as_ref().unwrap()["approved"], true);
    assert_eq!(events(&fixture, "task_recovery").len(), 1);
    assert_eq!(git::head(&project).unwrap(), head);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_recorded_manual_review_is_applied_without_another_review() {
    let fixture = fixture(Team::NoQualityGates);
    let task = written_change(&fixture);
    let request = manual_review_request(&fixture, &task);
    let fixture = {
        let core = fixture.core.clone();
        let worker = std::thread::spawn(move || {
            let _ = core.recover_task(request);
        });
        wait_entered(&fixture, 0);
        let integration = fixture.core.locks.integration();
        release(&fixture);
        wait_for("the reviewer did not finish", || {
            fixture
                .core
                .store
                .db()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE status='done')",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap()
        });
        force_stop(&fixture);
        drop(integration);
        worker.join().unwrap();
        restart(fixture)
    };
    assert_eq!(claims(&fixture), ["manual_review"]);
    for _ in 0..2 {
        continue_session(&fixture);
        wait_for("the recorded verdict was not applied", || {
            !events(&fixture, "task_recovery").is_empty()
        });
        settled(&fixture);
    }
    let reviewed = fixture.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(reviewed.status, "needs_user");
    assert_eq!(reviewed.verdict.as_ref().unwrap()["approved"], true);
    assert_eq!(events(&fixture, "task_recovery").len(), 1);
    assert_eq!(turns_run(&fixture, "reviewer:"), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}
