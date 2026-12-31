use super::*;
use crate::lean::store::InterruptionClaim;

mod failed;
mod integrated;
mod reset;

pub(in super::super) const HELD: &str =
    "the daemon restarted while this session had work in progress";

pub(super) fn spec(id: &str, goal: &str) -> Value {
    let mut spec = contract(goal);
    spec["id"] = json!(id);
    spec
}

fn writer_spec(id: &str) -> Value {
    let mut writer = spec(id, "Change the source");
    writer["kind"] = json!("implementation");
    writer["change_kind"] = json!("code");
    writer
}

fn two_writers() -> Vec<Value> {
    vec![writer_spec("t1"), writer_spec("t2")]
}

fn two_tasks() -> Vec<Value> {
    vec![spec("t1", "Inspect"), spec("t2", "Measure")]
}

fn planned(fixture: &Fixture, specs: &[Value]) -> Vec<Task> {
    let store = &fixture.core.store;
    let tasks = store.add_plan(&fixture.conversation, specs).unwrap();
    let scope = store
        .create_scope(&fixture.conversation, "Inspect the project")
        .unwrap();
    store
        .bind_plan_scope(&fixture.conversation, &tasks[0].plan_id, &scope.id)
        .unwrap();
    tasks
}

pub(super) fn start_planned(fixture: &Fixture, specs: &[Value]) -> Vec<Task> {
    if fixture
        .core
        .store
        .workflow(&fixture.conversation)
        .unwrap()
        .interviewing()
    {
        confirm_interview(fixture);
    }
    let tasks = planned(fixture, specs);
    let (conversation, plan) = (&fixture.conversation, &tasks[0].plan_id);
    fixture
        .core
        .start_plan(conversation, plan, |store, cancel| {
            store.queue_plan_cancellable(conversation, plan, cancel)
        })
        .unwrap();
    tasks
}

fn record_worker_sessions(fixture: &Fixture, running: usize) {
    wait_for("the workers did not start", || {
        launches(fixture).len() == running
    });
    let store = &fixture.core.store;
    let turns: Vec<String> = store
        .db()
        .prepare("SELECT id FROM turns WHERE status='running' AND role LIKE 'worker:%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    for turn in turns {
        store
            .set_session(&turn, &format!("session-{turn}"))
            .unwrap();
    }
}

pub(super) fn held_tasks(
    agents: AgentSet,
    specs: &[Value],
    running: usize,
) -> (Fixture, Vec<Task>) {
    let mut tasks = vec![];
    let fixture = stop_in_review(fixture(agents), |fixture| {
        tasks = start_planned(fixture, specs);
        record_worker_sessions(fixture, running);
        None
    });
    (fixture, tasks)
}

pub(super) fn revise(fixture: &Fixture, plan: &str, tasks: Value, retire: &[&str]) -> Result<()> {
    let base = fixture.core.store.plan_revision(plan).unwrap();
    let revision = serde_json::from_value(json!({
        "plan": plan, "base_revision": base, "reason": "the user's edit",
        "tasks": tasks, "retire": retire,
    }))
    .unwrap();
    let request = ConversationRequest::RevisePlan {
        conversation: fixture.conversation.clone(),
        operation_id: None,
        revision: Box::new(revision),
        request_ai_review: false,
    };
    let project = fixture.directory.path().join("project");
    let config = fixture.directory.path().join("settings.toml");
    let request = Request::Conversation(request);
    handle(&fixture.core, &project, &config, request, None).map(|_| ())
}

fn restart_again(fixture: Fixture) -> Fixture {
    force_stop(&fixture);
    restart(fixture)
}

pub(in super::super) fn assert_quiet_restart(fixture: Fixture) -> Fixture {
    assert!(!fixture.core.store.paused(&fixture.conversation).unwrap());
    let told = notices(&fixture, HELD);
    let fixture = restart_again(fixture);
    assert!(!fixture.core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(notices(&fixture, HELD), told);
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    fixture
}

/// The runner reports a blocked plan to the orchestrator, which starts later.
pub(super) fn answered(fixture: &Fixture) {
    wait_for("the blocked plan was not answered", || {
        let core = &fixture.core;
        let conversation = &fixture.conversation;
        let messages = core.store.messages_after(conversation, 0).unwrap();
        messages
            .iter()
            .any(|message| message.text.starts_with("Tasks need coordination"))
            && core.pending_orchestration(conversation).unwrap().is_none()
            && !core.busy()
    });
}

pub(super) fn pending_claims(fixture: &Fixture) -> Vec<InterruptionClaim> {
    fixture
        .core
        .store
        .pending_interruption_claims(&fixture.conversation)
        .unwrap()
}

fn claims_of(fixture: &Fixture, task: &Task) -> Vec<String> {
    pending_claims(fixture)
        .into_iter()
        .filter(|claim| claim.task_id.as_ref() == Some(&task.id) || claim.owner_id == task.id)
        .map(|claim| claim.owner_kind)
        .collect()
}

fn finished_any_audit_cleanup(fixture: &Fixture) -> bool {
    let finishing = fixture.core.activity.finishing.lock().unwrap();
    events(fixture, "audit").is_empty()
        || !events(fixture, "session_completed").is_empty()
            && !finishing.contains_key(&fixture.conversation)
}

pub(super) fn finish(fixture: &Fixture, plan: &str) {
    release(fixture);
    continue_session(fixture);
    wait_for("the plan did not finish", || {
        let core = &fixture.core;
        let conversation = &fixture.conversation;
        !events(fixture, "plan_report_published").is_empty()
            && !core.unfinished_plan_report_wake(conversation).unwrap()
            && core.store.plan(plan).unwrap()[0].status == "approved"
            && !core.busy()
            && finished_any_audit_cleanup(fixture)
    });
}

fn interrupt_repair_and_review(fixture: &Fixture, task: &Task) {
    let repair = WorkflowAssignment {
        owner_kind: "repair".into(),
        owner_id: task.id.clone(),
        payload: None,
        request_key: None,
        binding: None,
    };
    let store = &fixture.core.store;
    for (role, assignment) in [("worker", Some(repair)), ("reviewer", None)] {
        store
            .start_turn_with_assignment(
                &fixture.conversation,
                &format!("{role}:{}", task.id),
                "codex",
                0,
                Some(&task.plan_id),
                assignment,
                None,
            )
            .unwrap();
    }
    store.interrupt_running_turns().unwrap();
}

#[test]
fn a_removed_task_leaves_no_attempt_claim() {
    let (fixture, tasks) = held_tasks(AgentSet::NONE, &two_tasks(), 2);
    assert_eq!(claims_of(&fixture, &tasks[1]), ["turn", "task"]);
    interrupt_repair_and_review(&fixture, &tasks[1]);

    revise(&fixture, &tasks[0].plan_id, json!([]), &["t2"]).unwrap();
    let fixture = restart_again(fixture);
    let left = claims_of(&fixture, &tasks[1]);
    assert!(left.is_empty(), "{left:?}");
    assert!(!claims_of(&fixture, &tasks[0]).is_empty());
    assert!(fixture.core.store.paused(&fixture.conversation).unwrap());

    finish(&fixture, &tasks[0].plan_id);
    assert!(launches(&fixture)[2..].contains(&"resumed".to_owned()));
    assert_quiet_restart(fixture);
}

#[test]
fn a_replaced_plan_leaves_no_attempt_claim() {
    let (fixture, old) = held_tasks(AgentSet::NONE, &two_tasks(), 2);
    let new = start_planned(&fixture, &[spec("t3", "Replace")]);
    let fixture = restart_again(fixture);
    for task in &old {
        let left = claims_of(&fixture, task);
        assert!(left.is_empty(), "{left:?}");
    }
    finish(&fixture, &new[0].plan_id);
    assert_quiet_restart(fixture);
}

#[test]
fn a_replaced_plan_leaves_no_claim_of_its_interrupted_audit() {
    let cancel = Arc::new(AtomicBool::new(false));
    let fixture = stop_in_review(fixture(audited()), |fixture| {
        Some(start(fixture, Workflow::Audit, &cancel))
    });
    assert_eq!(claims(&fixture), ["turn", "audit"]);
    let new = start_planned(&fixture, &[spec("t3", "Replace")]);
    let old_audit = |fixture: &Fixture| {
        pending_claims(fixture)
            .iter()
            .filter(|claim| claim.plan_id.as_ref() != Some(&new[0].plan_id))
            .count()
    };
    assert_eq!(old_audit(&fixture), 0);
    let fixture = restart_again(fixture);
    assert_eq!(old_audit(&fixture), 0);
    finish(&fixture, &new[0].plan_id);
    assert_quiet_restart(fixture);
}
