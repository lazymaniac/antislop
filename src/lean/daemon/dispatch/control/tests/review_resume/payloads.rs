use super::superseded::{finish, held_tasks, spec};
use super::*;
use crate::lean::core::task::execution::task_execution::worker::writer_worktree;

/// Per turn of `kind`: whether it stored a payload and whether its claim has one.
fn payloads(fixture: &Fixture, kind: &str) -> Vec<(bool, bool)> {
    fixture
        .core
        .store
        .db()
        .prepare(
            "SELECT a.payload IS NOT NULL,c.payload IS NOT NULL
             FROM turn_assignments a JOIN interruption_claims c
               ON c.origin_turn_id=a.turn_id AND c.owner_kind=a.owner_kind
             WHERE a.owner_kind=?1",
        )
        .unwrap()
        .query_map([kind], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap()
}

fn held_worker() -> Fixture {
    held_tasks(Team::NoQualityGates, &[spec("t1", "Inspect")], 1).0
}

fn held_queued_review() -> Fixture {
    stop_in_review(fixture(Team::NoQualityGates), |fixture| {
        request_review(fixture, PLAN_REVIEWER, "Check the approach");
        fixture
            .core
            .resume_agent_reviews(&fixture.conversation)
            .unwrap();
        record_running_session(fixture);
        None
    })
}

fn confirm_answered_interview(fixture: &Fixture) {
    confirm_interview(fixture);
    let store = &fixture.core.store;
    let asked = store
        .messages_after(&fixture.conversation, 0)
        .unwrap()
        .pop()
        .unwrap();
    let turn = store
        .start_turn(
            &fixture.conversation,
            "orchestrator",
            "codex",
            asked.seq,
            None,
        )
        .unwrap();
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
}

fn held_automatic_audit() -> Fixture {
    let fixture = fixture(Team::SmallChange);
    confirm_answered_interview(&fixture);
    let plan = audited_plan(&fixture);
    for sql in [
        "INSERT INTO plan_activations(plan_id,conversation_id) SELECT plan_id,conversation_id FROM tasks WHERE plan_id=?1",
        "UPDATE tasks SET status='approved' WHERE plan_id=?1",
    ] {
        fixture.core.store.db().execute(sql, [&plan]).unwrap();
    }
    stop_in_review(fixture, |fixture| {
        fixture
            .core
            .resume_plan(&fixture.conversation, &plan)
            .unwrap();
        record_running_session(fixture);
        None
    })
}

fn resolve_conflicts_in_replies(fixture: &Fixture) {
    let script = root(fixture).join("fake-codex");
    let replies = std::fs::read_to_string(&script).unwrap().replacen(
        "echo '{\"type\":\"thread.started\"",
        "[ -f .git ] && echo merged > source.txt\necho '{\"type\":\"thread.started\"",
        1,
    );
    std::fs::write(script, replies).unwrap();
}

fn conflicting_change(fixture: &Fixture) -> Task {
    let project = root(fixture).join("project");
    let commit = |dir: &Path, text: &str| {
        std::fs::write(dir.join("source.txt"), text).unwrap();
        git::commit_all(dir, git::CommitPurpose::TestFixture).unwrap()
    };
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    commit(&project, "base\n");
    let mut spec = contract("Change the source");
    spec["kind"] = json!("implementation");
    spec["change_kind"] = json!("code");
    let store = &fixture.core.store;
    let mut task = store
        .add_plan(&fixture.conversation, &[spec.clone()])
        .unwrap()
        .remove(0);
    let spec = serde_json::from_value(spec).unwrap();
    let checkout = writer_worktree(&fixture.core, &mut task, &spec, &project)
        .unwrap()
        .unwrap();
    task.result = Some(commit(&checkout, "changed\n"));
    let session = fixture
        .core
        .session_worktree(&fixture.conversation, &project)
        .unwrap();
    commit(&session, "concurrent\n");
    task.round = 1;
    task.verdict = Some(json!({"approved":true,"findings":[],"coverage":{},"round":1}));
    store.update_task(&task).unwrap();
    let scope = store
        .create_scope(&fixture.conversation, "Change the source")
        .unwrap();
    store
        .bind_plan_scope(&fixture.conversation, &task.plan_id, &scope.id)
        .unwrap();
    task
}

fn held_repair() -> Fixture {
    // With no quality gates the change would land only in a final integration.
    let fixture = fixture(Team::SmallChange);
    resolve_conflicts_in_replies(&fixture);
    confirm_answered_interview(&fixture);
    let task = conflicting_change(&fixture);
    stop_in_review(fixture, |fixture| {
        let (conversation, plan) = (&fixture.conversation, &task.plan_id);
        fixture
            .core
            .start_plan(conversation, plan, |store, cancel| {
                store.queue_plan_cancellable(conversation, plan, cancel)
            })
            .unwrap();
        record_running_session(fixture);
        None
    })
}

type Held = fn() -> Fixture;

fn assert_payloads(kept: bool, cases: &[(&str, Held)]) {
    for (kind, held) in cases {
        let fixture = held();
        assert_eq!(payloads(&fixture, kind), [(kept, kept)], "{kind}");
    }
}

#[test]
fn kinds_whose_payload_nothing_reads_store_none_across_a_forced_stop() {
    assert_payloads(
        false,
        &[
            ("task", held_worker),
            ("repair", held_repair),
            ("code_review", || held_code_review().0),
            ("manual_review", || held_manual_review().0),
            ("audit", held_automatic_audit),
        ],
    );
}

#[test]
fn kinds_whose_payload_is_read_keep_it_across_a_forced_stop() {
    assert_payloads(
        true,
        &[
            ("proposal", held_proposal),
            ("revision_job", || held_revision().0),
            ("queued_review", held_queued_review),
            ("queued_audit", || held_audit().0),
        ],
    );
}

#[test]
fn a_finished_plan_stores_no_payload_for_its_task_and_audit_turns() {
    let (fixture, tasks) = held_tasks(Team::SmallChange, &[spec("t1", "Inspect")], 1);
    finish(&fixture, &tasks[0].plan_id);
    let stored: Vec<(String, bool)> = fixture
        .core
        .store
        .db()
        .prepare(
            "SELECT t.role,a.payload IS NOT NULL
             FROM turn_assignments a JOIN turns t ON t.id=a.turn_id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    for role in ["worker:", "reviewer:", AUDITOR] {
        assert!(
            stored.iter().any(|(run, _)| run.starts_with(role)),
            "{stored:?}"
        );
    }
    assert!(stored.iter().all(|(_, kept)| !kept), "{stored:?}");
}

#[test]
fn a_held_automatic_audit_resumes_its_session() {
    let fixture = held_automatic_audit();
    release(&fixture);
    continue_session(&fixture);
    wait_for("the audit was not published", || {
        !events(&fixture, "audit").is_empty()
    });
    settled(&fixture);
    assert_eq!(launches(&fixture)[..2], ["fresh", "resumed"]);
    assert_eq!(events(&fixture, "audit").len(), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_held_repair_resumes_its_session_and_lands() {
    let fixture = held_repair();
    assert_eq!(payloads(&fixture, "repair"), [(false, false)]);
    release(&fixture);
    continue_session(&fixture);
    let plan = proposed_plan(&fixture);
    wait_for("the repaired change was not approved", || {
        fixture.core.store.plan(&plan).unwrap()[0].status == "approved"
    });
    settled(&fixture);
    assert_eq!(launches(&fixture)[..2], ["fresh", "resumed"]);
    assert_eq!(events(&fixture, "integration").len(), 1);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
}

#[test]
fn a_published_queued_audit_consumes_its_requests() {
    let (fixture, plan) = recorded_audit_answering(&["Audit the result"]);
    assert_eq!(requests(&fixture, AUDITOR).len(), 1);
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
    assert!(requests(&fixture, AUDITOR).is_empty());
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    release(&fixture);
    continue_session(&fixture);
    settled(&fixture);
    assert!(launches(&fixture).is_empty());
    assert_eq!(events(&fixture, "audit").len(), 1);
}
