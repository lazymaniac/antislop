use super::*;
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use crate::lean::store::provider_blocks::{
    Learned, SwitchOutcome, SwitchRequest, UNKNOWN_RESET_WAIT,
};
use crate::lean::store::{
    ApprovalRequest, ReviewRiskBinding, ReviewRiskSelection, ReviewTurnRequest, RunContext,
    SessionInfo, WorkflowAssignment,
};
use crate::lean::turn_result::TurnResult;
use crate::lean::{ORCHESTRATOR, PLANNER};
use serde_json::json;
use std::slice;

pub(super) struct Fixture {
    dir: tempfile::TempDir,
    pub(super) store: Store,
    pub(super) conversation: String,
    message: u64,
}

pub(super) fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    store
        .add_message(&conversation, "user", "keep this request")
        .unwrap();
    let message = store.messages_after(&conversation, 0).unwrap()[0].seq;
    Fixture {
        dir,
        store,
        conversation,
        message,
    }
}

impl Fixture {
    pub(super) fn turn(&self, role: &str, plan: Option<&str>) -> Turn {
        self.turn_in(&self.conversation, role, plan)
    }

    pub(super) fn turn_in(&self, conversation: &str, role: &str, plan: Option<&str>) -> Turn {
        self.store
            .start_turn(conversation, role, "claude", self.message, plan)
            .unwrap()
    }

    pub(super) fn other_conversation(&self) -> String {
        self.store.create_conversation("/elsewhere").unwrap().id
    }

    pub(super) fn query_plan(&self, sql: &str, values: [&str; 4]) -> Vec<String> {
        let db = self.store.db();
        let mut statement = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        statement
            .query_map(values, |row| row.get("detail"))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    pub(super) fn task(&self) -> Task {
        self.store
            .add_plan(
                &self.conversation,
                &[json!({"id":"local","title":"Local","acceptance_criteria":[{"id":"C1","text":"verified"}],"goal":"g","change_kind":"code","kind":"implementation","reviewer":{"summary":"Check"}})],
            )
            .unwrap()
            .remove(0)
    }

    fn kinds(&self, kind: &str) -> Vec<Event> {
        self.store
            .events_since(&self.conversation, 0, 1000)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == kind)
            .collect()
    }

    fn snapshot(&self) -> Vec<String> {
        let db = self.store.db();
        [
            "turns",
            "events",
            "mail",
            "agent_questions",
            "approvals",
            "agent_results",
            "turn_inputs",
            "turn_scopes",
            "turn_review_risk_bindings",
        ]
        .iter()
        .flat_map(|table| {
            let mut query = db
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
                .unwrap();
            let columns = query.column_count();
            query
                .query_map([], |row| {
                    let values = (0..columns)
                        .map(|column| row.get::<_, rusqlite::types::Value>(column))
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(format!("{table}: {values:?}"))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        })
        .collect()
    }

    fn pending_work(&self, turn: &Turn) -> (u64, String, String) {
        let mail = self
            .store
            .add_mail(
                &self.conversation,
                &turn.role,
                &Mail {
                    id: 0,
                    sender: "user".into(),
                    recipient: turn.role.clone(),
                    kind: "agent_work".into(),
                    text: "also do this".into(),
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )
            .unwrap()
            .id;
        assert!(
            self.store
                .mark_steered(&self.conversation, mail, &turn.id)
                .unwrap()
        );
        let question = self
            .store
            .ask_agent_question(&self.conversation, &turn.id, "scope", "May I?")
            .unwrap();
        let approval = self
            .store
            .open_approval(
                &self.conversation,
                &ApprovalRequest {
                    turn: &turn.id,
                    role: &turn.role,
                    provider: "claude",
                    kind: "command",
                    summary: "run it",
                    options: &json!([{"id":"yes"},{"id":"no"}]),
                    fingerprint: &turn.id,
                    decider: "user",
                },
            )
            .unwrap();
        (mail, question, approval)
    }
}

pub(super) fn quota() -> ProviderBlock {
    ProviderBlock {
        cause: BlockCause::Quota,
        reason: "usage limit reached, token=sk-do-not-store".into(),
        resets_at_ms: Some(1_900_000_000_000),
    }
}

pub(super) fn request<'a>(turn: &'a Turn, block: &'a ProviderBlock) -> SwitchRequest<'a> {
    SwitchRequest {
        blocked_turn: &turn.id,
        role: &turn.role,
        from_profile: "primary",
        from_provider: "claude",
        to_profile: "backup",
        to_provider: "codex",
        block,
        learned: None,
        launched: true,
        prompt_bytes: Some(321),
        upto_message: turn.upto_message,
        plan_id: turn.plan_id.as_deref(),
    }
}

fn switch(store: &Store, turn: &Turn) -> Turn {
    match store.switch_turn(request(turn, &quota())).unwrap() {
        SwitchOutcome::Switched(successor) => successor,
        other => panic!("expected a switch, got {other:?}"),
    }
}

fn completed(report: &str) -> TurnResult {
    TurnResult::Completed {
        summary: report.into(),
        report: report.into(),
        commit_message: String::new(),
        selection: None,
    }
}

#[test]
fn a_switch_fails_the_blocked_turn_and_runs_one_recorded_successor() {
    let fixture = fixture();
    let blocked = fixture.turn("orchestrator", None);
    let successor = switch(&fixture.store, &blocked);

    let turns = fixture.store.sessions(&fixture.conversation).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].turn_id, blocked.id);
    assert_eq!(turns[0].status, "failed");
    let error = turns[0].error.clone().unwrap();
    assert!(error.contains("usage limit reached"), "{error}");
    assert!(!error.contains("sk-do-not-store"), "{error}");
    assert_eq!(turns[1].turn_id, successor.id);
    assert_eq!(turns[1].status, "running");
    assert_eq!(turns[1].provider, "codex");
    assert_eq!(turns[1].role, blocked.role);
    assert_eq!(turns[1].plan_id, blocked.plan_id);
    assert_eq!(turns[1].upto_message, fixture.message);

    let finished = fixture.kinds("turn_finished");
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].turn_id.as_deref(), Some(blocked.id.as_str()));
    assert_eq!(
        finished[0].payload,
        json!({"role":"orchestrator","status":"failed","error":error,"prompt_bytes":321,
            "switched_to":successor.id})
    );
    let switched = fixture.kinds("agent_switched");
    assert_eq!(switched.len(), 1);
    assert_eq!(
        switched[0].payload,
        json!({"role":"orchestrator","from_profile":"primary","from_provider":"claude",
            "to_profile":"backup","to_provider":"codex","cause":"quota","reason":error,
            "resets_at_ms":1_900_000_000_000_i64,"from_turn":blocked.id,"to_turn":successor.id,
            "launched":true})
    );
    assert_eq!(Some(switched[0].created_ms), turns[0].finished_ms);
    assert!(finished[0].seq < switched[0].seq);
    assert!(fixture.kinds("mail_delivery_failed").is_empty());
    assert!(fixture.store.is_switch_successor(&successor.id).unwrap());
    assert!(!fixture.store.is_switch_successor(&blocked.id).unwrap());
}

#[test]
fn a_failure_at_the_last_step_leaves_the_database_unchanged() {
    let fixture = fixture();
    let blocked = fixture.turn("orchestrator", None);
    fixture.pending_work(&blocked);
    fixture
        .store
        .db()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_switch BEFORE INSERT ON events
             WHEN NEW.kind='agent_switched' BEGIN SELECT RAISE(ABORT,'injected failure'); END",
        )
        .unwrap();
    let before = fixture.snapshot();

    let error = fixture
        .store
        .switch_turn(request(&blocked, &quota()))
        .unwrap_err();
    assert!(error.to_string().contains("injected failure"), "{error}");
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn after_a_restart_the_successor_is_the_interrupted_turn_to_resume() {
    let Fixture {
        dir,
        store,
        conversation,
        message,
    } = fixture();
    let blocked = store
        .start_turn(&conversation, "orchestrator", "claude", message, None)
        .unwrap();
    let successor = switch(&store, &blocked);
    drop(store);

    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let schema: u32 = store
        .db()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(schema, 17);
    assert_eq!(
        store.interrupt_running_turns().unwrap(),
        slice::from_ref(&conversation)
    );
    let last = store
        .last_orchestration_turn(&conversation)
        .unwrap()
        .unwrap();
    assert_eq!(last.id, successor.id);
    assert_eq!(last.status, TurnStatus::Interrupted);
    assert!(store.is_switch_successor(&last.id).unwrap());
    assert!(store.last_orchestration_answered(&conversation).unwrap() < message);
}

/// Two stops, the second one while a fallback continues what the first cut off.
#[test]
fn a_successor_takes_over_the_interrupted_work_of_the_blocked_turn() {
    let fixture = fixture();
    let Fixture {
        store,
        conversation,
        message,
        ..
    } = &fixture;
    let task = fixture.task();
    let work = WorkflowAssignment::for_task("task", &task.id);
    let start = |origin: Option<&str>| {
        store
            .start_turn_with_assignment(
                conversation,
                &format!("worker:{}", task.id),
                "claude",
                *message,
                Some(&task.plan_id),
                Some(work.clone()),
                origin,
            )
            .unwrap()
    };
    let origin_of = |kind: &str, id: &str| {
        let claim = store.pending_workflow_interruption(kind, id).unwrap();
        claim.and_then(|claim| claim.origin_turn_id)
    };

    let first = start(None);
    store.interrupt_running_turns().unwrap();
    assert_eq!(origin_of("task", &task.id).as_ref(), Some(&first.id));
    let blocked = start(Some(&first.id));
    let successor = switch(store, &blocked);
    assert_eq!(successor.recovery_origin.as_ref(), Some(&first.id));
    assert_eq!(store.turn_assignment(&successor.id).unwrap(), Some(work));
    assert!(store.settle_recovery_successor(&successor.id).unwrap());

    store.interrupt_running_turns().unwrap();
    assert_eq!(origin_of("task", &task.id).as_ref(), Some(&successor.id));
    assert!(
        store
            .interruption_claim_for_turn(&blocked.id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_recorded_result_wins_over_a_switch() {
    let fixture = fixture();
    let blocked = fixture.turn("orchestrator", None);
    fixture
        .store
        .save_turn_result(&blocked.id, &completed("finished first"))
        .unwrap();
    let before = fixture.snapshot();

    let outcome = fixture
        .store
        .switch_turn(request(&blocked, &quota()))
        .unwrap();
    let SwitchOutcome::ResultRecorded(result) = outcome else {
        panic!("expected the recorded result, got {outcome:?}");
    };
    assert_eq!(
        serde_json::from_str::<TurnResult>(&result).unwrap(),
        completed("finished first")
    );
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_switched_turn_cannot_record_a_late_result_or_switch_again() {
    let fixture = fixture();
    let blocked = fixture.turn("orchestrator", None);
    let successor = switch(&fixture.store, &blocked);
    let before = fixture.snapshot();

    let error = fixture
        .store
        .save_turn_result(&blocked.id, &completed("too late"))
        .unwrap_err();
    assert!(error.to_string().contains("switched"), "{error}");
    let error = fixture
        .store
        .switch_turn(request(&blocked, &quota()))
        .unwrap_err();
    assert!(error.to_string().contains("not running"), "{error}");
    assert_eq!(fixture.snapshot(), before);

    fixture
        .store
        .save_turn_result(&successor.id, &completed("only result"))
        .unwrap();
    let results: i64 = fixture
        .store
        .db()
        .query_row("SELECT count(*) FROM agent_results", [], |row| row.get(0))
        .unwrap();
    assert_eq!(results, 1);
}

#[test]
fn a_switch_releases_what_waited_on_the_blocked_turn() {
    let fixture = fixture();
    let task = fixture.task();
    let blocked = fixture.turn(&format!("worker:{}", task.id), Some(&task.plan_id));
    let (mail, question, approval) = fixture.pending_work(&blocked);
    let other = fixture.turn("orchestrator", None);
    let (_, other_question, other_approval) = fixture.pending_work(&other);

    let successor = switch(&fixture.store, &blocked);
    assert_eq!(successor.plan_id.as_deref(), Some(task.plan_id.as_str()));

    let pending = fixture
        .store
        .pending_mail(&fixture.conversation, &blocked.role)
        .unwrap();
    assert_eq!(
        pending.iter().map(|mail| mail.id).collect::<Vec<_>>(),
        [mail]
    );
    let requeued = fixture.kinds("mail_delivery_failed");
    assert_eq!(requeued.len(), 1);
    assert_eq!(requeued[0].payload["ids"], json!([mail]));
    let question_state = |id: &str| {
        fixture
            .store
            .agent_question(&fixture.conversation, id, None)
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(question_state(&question), "invalidated");
    assert_eq!(question_state(&other_question), "pending");
    assert_eq!(fixture.store.approval_state(&approval).unwrap().0, "closed");
    assert_eq!(
        fixture.store.approval_state(&other_approval).unwrap().0,
        "open"
    );
    let resolved = fixture.kinds("approval_resolved");
    assert_eq!(resolved.len(), 1);
    assert_eq!(
        resolved[0].payload,
        json!({"request":approval,"state":"closed","reason":"agent_switched"})
    );
}

#[test]
fn a_reviewer_successor_keeps_the_pinned_risk_selection() {
    let fixture = fixture();
    let task = fixture.task();
    let selection = vec![ReviewRiskSelection::new("R7", "pinned before the switch")];
    let blocked = fixture
        .store
        .start_review_turn(
            ReviewTurnRequest {
                conversation: &fixture.conversation,
                task: &task.id,
                provider: "claude",
                upto_message: fixture.message,
                plan_id: Some(&task.plan_id),
                expected_generation: 0,
            },
            &selection,
        )
        .unwrap();

    let successor = switch(&fixture.store, &blocked);
    assert_eq!(successor.role, blocked.role);
    assert_eq!(
        fixture
            .store
            .review_risk_binding_for_turn(&successor.id)
            .unwrap(),
        ReviewRiskBinding::Pinned(selection)
    );
    let marked: bool = fixture
        .store
        .db()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM turn_review_risk_bindings WHERE turn_id=?1)",
            [&successor.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(marked);

    fixture
        .store
        .db()
        .execute(
            "INSERT INTO task_inputs(task_id,generation) VALUES(?1,1)
             ON CONFLICT(task_id) DO UPDATE SET generation=1",
            [&task.id],
        )
        .unwrap();
    let before = fixture.snapshot();
    let error = fixture
        .store
        .switch_turn(request(&successor, &quota()))
        .unwrap_err();
    assert!(error.to_string().contains("generation"), "{error}");
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_turn_that_bound_its_plan_while_running_still_switches() {
    let fixture = fixture();
    let task = fixture.task();
    let blocked = fixture.turn("orchestrator", None);
    fixture
        .store
        .dependency_plan(&fixture.conversation, &blocked.role, &blocked.id)
        .unwrap();

    let successor = switch(&fixture.store, &blocked);
    assert_eq!(successor.plan_id.as_deref(), Some(task.plan_id.as_str()));
}

#[test]
fn a_request_that_does_not_match_the_blocked_turn_changes_nothing() {
    let fixture = fixture();
    let blocked = fixture.turn("orchestrator", None);
    let before = fixture.snapshot();
    let block = quota();
    let mut wrong = request(&blocked, &block);
    wrong.upto_message += 1;
    let mut other_plan = request(&blocked, &block);
    other_plan.plan_id = Some("another-plan");

    for wrong in [wrong, other_plan] {
        let error = fixture.store.switch_turn(wrong).unwrap_err();
        assert!(error.to_string().contains("does not match"), "{error}");
    }
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn turn_history_names_the_profile_that_ran_even_when_its_cli_never_launched() {
    let fixture = fixture();
    let task = fixture.task();
    let role = format!("worker:{}", task.id);
    let first = fixture.turn(&role, Some(&task.plan_id));
    let block = quota();
    let mut never_launched = request(&first, &block);
    never_launched.launched = false;
    let SwitchOutcome::Switched(second) = fixture.store.switch_turn(never_launched).unwrap() else {
        panic!("expected a switch");
    };
    let mut again = request(&second, &block);
    (again.from_profile, again.from_provider) = ("backup", "codex");
    (again.to_profile, again.to_provider) = ("last", "gemini");
    let SwitchOutcome::Switched(third) = fixture.store.switch_turn(again).unwrap() else {
        panic!("expected a switch");
    };
    fixture
        .store
        .record_run_context(&RunContext {
            turn_id: third.id.clone(),
            conversation: fixture.conversation.clone(),
            role: role.clone(),
            provider: "gemini".into(),
            profile: "last-as-launched".into(),
            cwd: fixture.dir.path().to_path_buf(),
            add_dirs: Vec::new(),
            provider_thread_id: None,
            provider_session_id: None,
        })
        .unwrap();

    let named = |turns: &[SessionInfo]| -> Vec<_> {
        turns
            .iter()
            .map(|turn| {
                (
                    turn.profile.clone().unwrap(),
                    turn.provider.clone(),
                    turn.switched_to.clone(),
                )
            })
            .collect()
    };
    let expected = [
        ("primary".into(), "claude".into(), Some(second.id.clone())),
        ("backup".into(), "codex".into(), Some(third.id.clone())),
        ("last-as-launched".into(), "gemini".into(), None),
    ];
    let sessions = fixture.store.sessions(&fixture.conversation).unwrap();
    assert_eq!(named(&sessions), expected);
    let history = fixture
        .store
        .plan_history(&fixture.conversation, &task.plan_id)
        .unwrap();
    assert_eq!(named(&history.turns), expected);
    assert_eq!(
        history.agents[0].profile.as_deref(),
        Some("last-as-launched")
    );
    assert_eq!(history.agents[0].provider, "gemini");

    let round = fixture.store.task_round(&task.id, task.round).unwrap();
    let turn = &round["turns"][0];
    assert_eq!(turn["turn_id"], first.id.as_str());
    assert_eq!(turn["profile"], "primary");
    assert_eq!(turn["provider"], "claude");
    assert_eq!(turn["switched_to"], second.id.as_str());

    let older: SessionInfo = serde_json::from_value(json!({
        "turn_id":"t","role":"orchestrator","provider":"claude","session_id":null,
        "status":"done","error":null,"upto_message":1,"started_ms":1,"finished_ms":2,"pid":null
    }))
    .unwrap();
    assert_eq!((older.profile, older.switched_to), (None, None));
}

#[test]
fn an_existing_database_gains_the_block_table_on_open() {
    let Fixture { dir, store, .. } = fixture();
    store
        .db()
        .execute_batch("DROP TABLE provider_blocks")
        .unwrap();
    drop(store);

    let reopened = Store::open(&dir.path().join("core.db")).unwrap();
    assert!(reopened.remembered_block("signature", 0).unwrap().is_none());
    let version: u32 = reopened
        .db()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 17);
}

#[test]
fn a_later_block_replaces_the_remembered_one_and_an_earlier_one_does_not() {
    let fixture = fixture();
    let store = &fixture.store;
    let learned = |at_ms| Learned {
        signature: "signature",
        at_ms,
    };
    let login = ProviderBlock {
        cause: BlockCause::Login,
        reason: "Not logged in".into(),
        resets_at_ms: None,
    };
    let wait = UNKNOWN_RESET_WAIT.as_millis() as i64;

    store.save_provider_block(learned(1_000), &quota()).unwrap();
    store.save_provider_block(learned(2_000), &login).unwrap();
    store.save_provider_block(learned(1_500), &quota()).unwrap();

    assert_eq!(
        store
            .remembered_block("signature", 2_000 + wait - 1)
            .unwrap(),
        Some(login)
    );
    assert_eq!(
        store.remembered_block("signature", 2_000 + wait).unwrap(),
        None
    );
}

#[test]
fn a_switch_remembers_only_a_block_it_just_learned_of() {
    let fixture = fixture();
    let remembered = |signature| fixture.store.remembered_block(signature, 0).unwrap();
    let block = quota();
    let turn = fixture.turn(ORCHESTRATOR, None);
    let passed_over = request(&turn, &block);
    fixture.store.switch_turn(passed_over).unwrap();
    assert_eq!(remembered("signature"), None);

    let turn = fixture.turn(PLANNER, None);
    let learned = |at_ms| Learned {
        signature: "signature",
        at_ms,
    };
    let older = ProviderBlock {
        reason: "an older limit".into(),
        ..block.clone()
    };
    fixture
        .store
        .save_provider_block(learned(0), &older)
        .unwrap();
    let mut refused = request(&turn, &block);
    refused.learned = Some(learned(1));
    fixture.store.switch_turn(refused).unwrap();
    let redacted = ProviderBlock {
        reason: "usage limit reached, [REDACTED]".into(),
        ..block
    };
    assert_eq!(remembered("signature"), Some(redacted));
}

#[test]
fn a_switch_never_restores_a_lifted_block_or_replaces_a_newer_one() {
    let fixture = fixture();
    let store = &fixture.store;
    let learned = |at_ms| Learned {
        signature: "signature",
        at_ms,
    };
    let block = quota();
    let newer = ProviderBlock {
        cause: BlockCause::Login,
        reason: "Not logged in".into(),
        resets_at_ms: None,
    };
    let switch_learned_at_1 = |role| {
        let turn = fixture.turn(role, None);
        let mut refused = request(&turn, &block);
        refused.learned = Some(learned(1));
        store.switch_turn(refused).unwrap();
    };

    store.save_provider_block(learned(1), &block).unwrap();
    store.lift_provider_block("signature", 2).unwrap();
    switch_learned_at_1(ORCHESTRATOR);
    assert_eq!(store.remembered_block("signature", 0).unwrap(), None);
    let switched = fixture.kinds("agent_switched");
    assert_eq!(switched.len(), 1);
    assert_eq!(switched[0].payload["cause"], "quota");
    assert_eq!(
        switched[0].payload["reason"],
        "usage limit reached, [REDACTED]"
    );

    store.save_provider_block(learned(5), &newer).unwrap();
    switch_learned_at_1(PLANNER);
    assert_eq!(store.remembered_block("signature", 0).unwrap(), Some(newer));
}
