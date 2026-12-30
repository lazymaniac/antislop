use super::*;

#[test]
fn completed_followup_restarts_interview_without_erasing_history() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let first = store
        .add_message(&conversation.id, "user", "First goal")
        .unwrap();
    store
        .interview_summary(&conversation.id, "First scope", first.seq)
        .unwrap();
    store.confirm_scope_for_test(&conversation.id);
    let run = store.create_scope(&conversation.id, "First goal").unwrap();
    let tasks = store
        .add_plan(
            &conversation.id,
            &[serde_json::json!({"id":"implementation","title":"Implementation","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Deliver behavior","change_kind": "code", "kind":"implementation","reviewer":{"summary": "Inspect behavior"}})],
        )
        .unwrap();
    let plan = &tasks[0].plan_id;
    store
        .bind_plan_scope(&conversation.id, plan, &run.id)
        .unwrap();
    store.queue_plan(&conversation.id, plan).unwrap();
    // A message while work remains must not reset its workflow.
    store
        .add_message(&conversation.id, "user", "More context")
        .unwrap();
    assert_eq!(
        store.workflow(&conversation.id).unwrap().phase,
        "implementation"
    );
    store.set_plan_status(plan, "queued", "approved").unwrap();
    store
        .add_message(&conversation.id, "runtime", "Finished")
        .unwrap();
    assert_eq!(
        store.workflow(&conversation.id).unwrap().phase,
        "implementation"
    );
    store
        .add_message(&conversation.id, "user", "Next goal")
        .unwrap();
    let workflow = store.workflow(&conversation.id).unwrap();
    assert_eq!(workflow.phase, "interview");
    assert!(workflow.summary.is_empty());
    assert_eq!(workflow.upto_message, 0);
    assert_eq!(
        store.scope(&conversation.id, &run.id).unwrap().summary,
        "First goal"
    );
    assert_eq!(store.plan(plan).unwrap()[0].status, "approved");
    store
        .add_message(&conversation.id, "user", "Next constraint")
        .unwrap();
    assert_eq!(store.workflow(&conversation.id).unwrap().phase, "interview");
}

#[test]
fn a_rejected_final_audit_or_a_decision_answer_keeps_the_goal_open() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let first = store
        .add_message(&conversation.id, "user", "First goal")
        .unwrap();
    store
        .interview_summary(&conversation.id, "First scope", first.seq)
        .unwrap();
    store.confirm_scope_for_test(&conversation.id);
    let run = store.create_scope(&conversation.id, "First goal").unwrap();
    let tasks = store
        .add_plan(
            &conversation.id,
            &[serde_json::json!({"id":"implementation","title":"Implementation","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Deliver behavior","change_kind": "code", "kind":"implementation","reviewer":{"summary": "Inspect behavior"}})],
        )
        .unwrap();
    let plan = &tasks[0].plan_id;
    store
        .bind_plan_scope(&conversation.id, plan, &run.id)
        .unwrap();
    store.queue_plan(&conversation.id, plan).unwrap();
    store.set_plan_status(plan, "queued", "approved").unwrap();
    let audit = |approved: bool| {
        store
            .append_event(
                &conversation.id,
                None,
                Some(plan),
                "audit",
                &serde_json::json!({"approved": approved, "plan": plan}),
            )
            .unwrap();
    };
    let still_open = |text: &str| {
        store.add_message(&conversation.id, "user", text).unwrap();
        let workflow = store.workflow(&conversation.id).unwrap();
        workflow.phase == "implementation"
            && store.plan_scope_id(plan).unwrap().as_deref() == Some(run.id.as_str())
    };
    audit(false);
    assert!(still_open("Fix what the audit found"));
    audit(true);
    assert!(still_open(
        "Interview answer (scope-1a2b)\nQuestion: Add?\nAnswer: Approve"
    ));
    assert!(!still_open("Next goal"));
}

#[test]
fn automatic_planning_is_fresh_idempotent_and_does_not_forge_user_approval() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    assert!(!store.finish_interview(&conversation.id).unwrap());
    let first = store
        .add_message(&conversation.id, "user", "Inspect code")
        .unwrap();
    store
        .interview_summary(&conversation.id, "Inspect source", first.seq)
        .unwrap();
    let newer = store
        .add_message(&conversation.id, "user", "Also docs")
        .unwrap();
    assert!(!store.finish_interview(&conversation.id).unwrap());
    store
        .interview_summary(&conversation.id, "Inspect source and docs", newer.seq)
        .unwrap();
    store.confirm_scope_for_test(&conversation.id);
    assert!(!store.finish_interview(&conversation.id).unwrap());
    assert_eq!(store.workflow(&conversation.id).unwrap().phase, "planning");
    assert_eq!(
        store
            .messages_by(&conversation.id, "user", 0)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        store
            .messages_by(&conversation.id, "runtime", 0)
            .unwrap()
            .len(),
        1
    );
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened.workflow(&conversation.id).unwrap().phase,
        "planning"
    );
    assert_eq!(
        reopened.workflow(&conversation.id).unwrap().summary,
        "Inspect source and docs"
    );
}

#[test]
fn every_conversation_begins_in_its_interview() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let workflow = store.workflow(&conversation.id).unwrap();
    assert!(workflow.interviewing() && workflow.summary.is_empty());
    assert!(store.workflow("missing").is_err());
}

#[test]
fn execution_decisions_are_durable_idempotent_and_do_not_change_worker_questions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let turn = store
        .start_turn(&conversation.id, "orchestrator", "fixture", 0, None)
        .unwrap();
    let request = store
        .ask_agent_question(&conversation.id, &turn.id, "old", "Old question?")
        .unwrap();
    store
        .answer_agent_question(&conversation.id, &request, "Answered")
        .unwrap();
    let before = store.workflow(&conversation.id).unwrap();
    let question = serde_json::from_value(serde_json::json!({"id":"metadata-scope","context":"Read-only metadata access needs a scope decision.","question":"Allow this exact metadata scope?","options":[{"label":"Allow"},{"label":"Reject"}]})).unwrap();
    store
        .ask_user_decision(&conversation.id, &question)
        .unwrap();
    store
        .ask_user_decision(&conversation.id, &question)
        .unwrap();
    drop(store);
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let events = store.events_since(&conversation.id, 0, 100).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "user_decision_requested")
            .count(),
        1
    );
    assert_eq!(
        store.workflow(&conversation.id).unwrap().phase,
        before.phase
    );
    assert_eq!(
        store
            .agent_question(&conversation.id, &request, None)
            .unwrap()["state"],
        "answered"
    );
    store.add_message(&conversation.id, "user", "Interview answer (metadata-scope)\nQuestion: Allow this exact metadata scope?\nAnswer: Reject").unwrap();
    assert_eq!(
        store
            .agent_question(&conversation.id, &request, None)
            .unwrap()["answer"],
        "Answered"
    );
    let mut changed = question.clone();
    changed.question = "Different decision?".into();
    assert!(
        store
            .ask_user_decision(&conversation.id, &changed)
            .unwrap_err()
            .to_string()
            .contains("already used")
    );
    let mut invalid = question;
    invalid.options.clear();
    assert!(store.ask_user_decision(&conversation.id, &invalid).is_err());
}

#[test]
fn every_planning_cycle_awaits_its_own_first_plan() {
    let pause = || std::thread::sleep(std::time::Duration::from_millis(3));
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let task = serde_json::json!({"id":"t1","title":"T","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","change_kind": "none", "kind":"analysis","reviewer":{"summary": "f"}});
    let settle = |request: &str| {
        let message = store
            .add_message(&conversation.id, "user", request)
            .unwrap();
        store
            .interview_summary(&conversation.id, request, message.seq)
            .unwrap();
        store.confirm_scope_for_test(&conversation.id);
    };
    assert!(!store.awaiting_first_plan(&conversation.id).unwrap());
    settle("first request");
    assert!(store.awaiting_first_plan(&conversation.id).unwrap());
    pause();
    let mut plan = store
        .add_plan(&conversation.id, std::slice::from_ref(&task))
        .unwrap()
        .remove(0);
    assert!(!store.awaiting_first_plan(&conversation.id).unwrap());

    // The plan ran to the end; the next request interviews again, and its
    // planning cycle is not satisfied by the previous plan.
    store.queue_plan(&conversation.id, &plan.plan_id).unwrap();
    plan.status = "approved".into();
    store.update_task(&plan).unwrap();
    pause();
    store
        .add_message(&conversation.id, "user", "second request")
        .unwrap();
    assert!(store.workflow(&conversation.id).unwrap().interviewing());
    assert!(!store.awaiting_first_plan(&conversation.id).unwrap());
    pause();
    settle("second request, agreed");
    assert!(store.awaiting_first_plan(&conversation.id).unwrap());
    pause();
    store.add_plan(&conversation.id, &[task]).unwrap();
    assert!(!store.awaiting_first_plan(&conversation.id).unwrap());
}

#[test]
fn only_the_newest_unanswered_decision_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    assert_eq!(store.open_user_decision(&conversation.id).unwrap(), None);
    let ask = |id: &str| {
        let question = serde_json::from_value(serde_json::json!({"id":id,"context":"A remediation needs a decision.","question":format!("Approve {id}?"),"options":[{"label":"Approve"},{"label":"Reject"}]})).unwrap();
        store
            .ask_user_decision(&conversation.id, &question)
            .unwrap();
    };
    ask("consolidate");
    ask("remediate");
    let open = store.open_user_decision(&conversation.id).unwrap().unwrap();
    assert_eq!(open.unwrap().id, "remediate");
    // Answering the newest leaves none open: the older one was superseded.
    store
        .add_message(
            &conversation.id,
            "user",
            "Interview answer (remediate)\nQuestion: Approve remediate?\nAnswer: Approve",
        )
        .unwrap();
    assert_eq!(
        store.open_user_decision(&conversation.id).unwrap(),
        Some(None)
    );
}

fn requirements<'a>(summary: &'a str, title: &'a str) -> Requirements<'a> {
    Requirements {
        summary,
        title,
        agents: &[],
    }
}

#[test]
fn changing_only_the_scope_title_requires_a_new_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let message = store
        .add_message(&conversation, "user", "Repair the runtime")
        .unwrap();
    store
        .record_requirements(
            &conversation,
            &requirements("Repair the runtime", "Original title"),
            message.seq,
        )
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let original = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .find(|e| e.kind == "scope_confirmation_requested")
        .unwrap();
    store
        .record_requirements(
            &conversation,
            &requirements("Repair the runtime", "Changed title"),
            message.seq,
        )
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let events = store.events_since(&conversation, 0, 100).unwrap();
    let requests = events
        .iter()
        .filter(|e| e.kind == "scope_confirmation_requested")
        .collect::<Vec<_>>();
    assert_eq!(requests.len(), 2);
    assert_ne!(
        requests[1].payload["question"]["id"],
        original.payload["question"]["id"]
    );
    assert_eq!(requests[1].payload["title"], "Changed title");
    store.confirm_scope_for_test(&conversation);
    assert_eq!(store.workflow(&conversation).unwrap().phase, "planning");
}

#[test]
fn confirming_open_scope_after_intervening_user_chat_starts_planning() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let first = store
        .add_message(&conversation, "user", "Repair the runtime")
        .unwrap();
    store
        .record_requirements(
            &conversation,
            &requirements("Repair the runtime scope", "Runtime repair"),
            first.seq,
        )
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let request = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .rev()
        .find(|e| e.kind == "scope_confirmation_requested")
        .unwrap();
    let question_id = request.payload["question"]["id"].as_str().unwrap();

    // User chats while the confirmation card remains open; orchestrator replies without changing scope.
    store
        .add_message(&conversation, "user", "Does that include restart handling?")
        .unwrap();
    store
        .add_message(&conversation, "orchestrator", "Yes, already covered.")
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");

    // Confirming the still-open scope card must promote the session into planning.
    store
        .add_message(
            &conversation,
            "user",
            &format!(
                "Interview answer ({question_id})\nQuestion: Do you confirm this scope so planning can begin?\nAnswer: Confirm scope"
            ),
        )
        .unwrap();
    assert_eq!(store.workflow(&conversation).unwrap().phase, "planning");
    assert!(store.awaiting_first_plan(&conversation).unwrap());
    assert_eq!(store.open_user_decision(&conversation).unwrap(), Some(None));
}

#[test]
fn requesting_changes_or_superseding_decision_invalidates_old_scope_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let first = store
        .add_message(&conversation, "user", "Build feature A")
        .unwrap();
    store
        .interview_summary(&conversation, "Build feature A", first.seq)
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let request = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .rev()
        .find(|e| e.kind == "scope_confirmation_requested")
        .unwrap();
    let question_id = request.payload["question"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Answering with Request changes closes this confirmation id.
    store
        .add_message(
            &conversation,
            "user",
            &format!("Interview answer ({question_id})\nAnswer: Request changes"),
        )
        .unwrap();
    // A replayed Confirm scope for the already-answered id must not promote.
    store
        .add_message(
            &conversation,
            "user",
            &format!("Interview answer ({question_id})\nAnswer: Confirm scope"),
        )
        .unwrap();
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
    assert!(!store.finish_interview(&conversation).unwrap());

    // A newer decision also supersedes an earlier unanswered scope confirmation.
    let updated = store
        .add_message(&conversation, "user", "Use scope B")
        .unwrap();
    store
        .interview_summary(&conversation, "Build feature B", updated.seq)
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let second_id = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .rev()
        .find(|e| e.kind == "scope_confirmation_requested")
        .unwrap()
        .payload["question"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let newer_decision: crate::lean::interview::Question = serde_json::from_value(
        serde_json::json!({"id":"other-decision","context":"Side decision.","question":"Approve side decision?","options":[{"label":"Approve"},{"label":"Reject"}]}),
    )
    .unwrap();
    store
        .ask_user_decision(&conversation, &newer_decision)
        .unwrap();
    store
        .add_message(
            &conversation,
            "user",
            &format!("Interview answer ({second_id})\nAnswer: Confirm scope"),
        )
        .unwrap();
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
}

#[test]
fn finish_interview_handles_runtime_upto_and_recovers_recorded_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    store
        .add_message(&conversation, "user", "Deliver the fix")
        .unwrap();
    let runtime = store
        .add_message(&conversation, "runtime", "Runtime notice")
        .unwrap();
    store
        .interview_summary(&conversation, "Deliver the fix", runtime.seq)
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let request = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .rev()
        .find(|e| e.kind == "scope_confirmation_requested")
        .expect("scope confirmation must be requested even when upto_message is a later runtime message");
    let question_id = request.payload["question"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Simulate a confirmation message already persisted before this fix (without scope_confirmed).
    let answer_text = format!(
        "Interview answer ({question_id})\nQuestion: Do you confirm this scope so planning can begin?\nAnswer: Confirm scope"
    );
    store
        .db()
        .execute(
            "INSERT INTO messages(conversation_id,author,text,created_ms) VALUES(?1,'user',?2,?3)",
            params![&conversation, &answer_text, now_ms()],
        )
        .unwrap();
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
    assert!(store.finish_interview(&conversation).unwrap());
    assert_eq!(store.workflow(&conversation).unwrap().phase, "planning");
    assert!(store.awaiting_first_plan(&conversation).unwrap());
}

#[test]
fn only_the_planners_own_current_open_decision_blocks_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let choice = |label: &str| crate::lean::interview::Choice {
        label: label.to_owned(),
        description: String::new(),
    };
    // No decision at all: nothing blocks.
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        None
    );
    // A decision raised by another author is not the planner's to wait on.
    let foreign = crate::lean::interview::Question {
        id: "orchestrator-question-1".to_owned(),
        context: "Which backend should serve the settings?".to_owned(),
        question: "Which backend?".to_owned(),
        options: vec![choice("Local"), choice("Remote")],
    };
    store.ask_user_decision(&conversation, &foreign).unwrap();
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        None
    );
    // The planner's own open decision blocks the plan.
    let mockup = crate::lean::interview::Question {
        id: format!("{PLANNER_DECISION_PREFIX}turn-1-mockup"),
        context: "Sketch:\n+------------------+".to_owned(),
        question: "Accept this layout, or revise it?".to_owned(),
        options: vec![choice("Accept"), choice("Revise")],
    };
    store.ask_user_decision(&conversation, &mockup).unwrap();
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        Some(mockup.clone())
    );
    // The answer closes it.
    store
        .add_message(
            &conversation,
            "user",
            &format!("Interview answer ({})\nAnswer: Accept", mockup.id),
        )
        .unwrap();
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        None
    );
    // A newer planner decision blocks again until answered...
    let next = crate::lean::interview::Question {
        id: format!("{PLANNER_DECISION_PREFIX}turn-2-mockup"),
        context: "Fresh sketch".to_owned(),
        question: "Accept this layout, or revise it?".to_owned(),
        options: vec![choice("Accept"), choice("Revise")],
    };
    store.ask_user_decision(&conversation, &next).unwrap();
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        Some(next.clone())
    );
    // ...but a user message that moves on supersedes the stale question.
    store
        .add_message(&conversation, "user", "skip the mockup and go ahead")
        .unwrap();
    assert_eq!(
        store.blocking_planner_decision(&conversation).unwrap(),
        None
    );
}

fn reframing_result(request: &str) -> crate::lean::turn_result::TurnResult {
    crate::lean::turn_result::TurnResult::Reframing {
        expert_contrast: "Experts measure first".into(),
        rawest_material: "Raw logs only".into(),
        methods_and_tools: "Benchmark and trace".into(),
        independent_evidence: "Independent evidence unavailable".into(),
        reframed_request: request.into(),
    }
}

#[test]
fn interview_reframing_records_once_atomically_and_replays_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let first = store
        .add_message(&conversation.id, "user", "Original request")
        .unwrap();
    let turn = store
        .start_turn(&conversation.id, "orchestrator", "fixture", first.seq, None)
        .unwrap();
    let boundary = store
        .interview_reframing_boundary(&conversation.id, &turn.id)
        .unwrap()
        .unwrap();
    assert_eq!(boundary.source_seq, first.seq);
    assert!(!boundary.already_recorded);
    assert!(
        store
            .record_interview_reframing(&conversation.id, &turn.id, &reframing_result("Reframed"))
            .unwrap()
    );
    assert!(
        store
            .record_interview_reframing(&conversation.id, &turn.id, &reframing_result("Reframed"))
            .unwrap()
    );
    assert!(
        store
            .record_interview_reframing(&conversation.id, &turn.id, &reframing_result("Other"))
            .is_err()
    );
    let events: Vec<_> = store
        .events_since(&conversation.id, 0, 100)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "interview_reframing")
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].payload["expert_contrast"],
        "Experts measure first"
    );
    assert_eq!(events[0].payload["reframed_request"], "Reframed");
    assert_eq!(events[0].payload["source_seq"], first.seq as i64);
    assert_eq!(events[0].payload["source_text"], "Original request");
    assert_eq!(events[0].payload["origin_turn"], turn.id);
    assert_eq!(store.workflow(&conversation.id).unwrap().phase, "interview");
    let pending = store
        .pending_interview_reframings(&conversation.id)
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].state, "pending");
    let fresh = store
        .start_turn(&conversation.id, "orchestrator", "fixture", first.seq, None)
        .unwrap();
    assert_eq!(
        store
            .bind_interview_reframing(&conversation.id, pending[0].entry_seq, &fresh.id, "sess-1")
            .unwrap(),
        "claimed"
    );
    store
        .complete_interview_reframing(&conversation.id, pending[0].entry_seq, &fresh.id, "sess-1")
        .unwrap();
    assert!(
        store
            .pending_interview_reframings(&conversation.id)
            .unwrap()
            .is_empty()
    );
    drop(store);
    let reopened = Store::open(&path).unwrap();
    let record = reopened
        .active_interview_reframing(&conversation.id)
        .unwrap()
        .unwrap();
    assert_eq!(record.state, "completed");
    assert_eq!(
        record.payload["independent_evidence"],
        "Independent evidence unavailable"
    );
}

fn orchestrator_turn(store: &Store, conversation: &str, upto: u64) -> String {
    store
        .start_turn(conversation, "orchestrator", "fixture", upto, None)
        .unwrap()
        .id
}

fn finish(store: &Store, turn: &str) {
    store
        .finish_turn(turn, crate::lean::store::TurnStatus::Done, None)
        .unwrap();
}

fn reframings(store: &Store, conversation: &str) -> Vec<crate::lean::store::Event> {
    store
        .events_since(conversation, 0, 1000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "interview_reframing")
        .collect()
}

/// Rewrites a database to what a build without reframing left behind.
fn as_legacy(store: &Store) {
    store
        .db()
        .execute_batch(
            "DROP TABLE interview_reframings;
             UPDATE events SET payload=json_remove(payload,'$.interview_entry','$.source_seq') WHERE kind='workflow';",
        )
        .unwrap();
}

#[test]
fn interview_reframing_accepts_later_work_and_survives_clarifications() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let info = store
        .add_message(&conversation, "user", "What does this do?")
        .unwrap();
    // An information-only turn answers without reframing.
    let turn = orchestrator_turn(&store, &conversation, info.seq);
    let boundary = store
        .interview_reframing_boundary(&conversation, &turn)
        .unwrap()
        .unwrap();
    let entry = boundary.entry_seq;
    finish(&store, &turn);
    store
        .add_message(&conversation, "orchestrator", "It does this")
        .unwrap();

    let work = store
        .add_message(&conversation, "user", "Then change it")
        .unwrap();
    let turn = orchestrator_turn(&store, &conversation, work.seq);
    let boundary = store
        .interview_reframing_boundary(&conversation, &turn)
        .unwrap()
        .unwrap();
    assert_eq!(boundary.entry_seq, entry);
    assert!(!boundary.already_recorded);
    assert_eq!(boundary.source_boundary, work.seq);
    assert_eq!(boundary.source_message_seqs, [info.seq, work.seq]);
    store
        .record_interview_reframing(&conversation, &turn, &reframing_result("Reframed"))
        .unwrap();
    finish(&store, &turn);
    let workflow = store.workflow(&conversation).unwrap();
    assert_eq!(
        (workflow.phase.as_str(), workflow.summary.as_str()),
        ("interview", "")
    );
    assert!(store.latest_user_decision(&conversation).unwrap().is_none());

    // Neither a question's answer nor a scope answer opens another record.
    let question = serde_json::from_value(serde_json::json!({
        "id":"q1","context":"Context","question":"Which?",
        "options":[{"label":"A","description":"One"},{"label":"B","description":"Two"}]
    }))
    .unwrap();
    store
        .ask_interview_question(&conversation, &question)
        .unwrap();
    for answer in ["Interview answer (q1)\nAnswer: A", "Request changes"] {
        let answer = store.add_message(&conversation, "user", answer).unwrap();
        let turn = orchestrator_turn(&store, &conversation, answer.seq);
        let boundary = store
            .interview_reframing_boundary(&conversation, &turn)
            .unwrap()
            .unwrap();
        assert!(boundary.already_recorded);
        assert_eq!(boundary.entry_seq, entry);
        assert!(
            store
                .record_interview_reframing(&conversation, &turn, &reframing_result("Another"))
                .is_err()
        );
        finish(&store, &turn);
        store
            .interview_summary(&conversation, "Scope", answer.seq)
            .unwrap();
        store.finish_interview(&conversation).unwrap();
    }
    assert_eq!(reframings(&store, &conversation).len(), 1);
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
}

#[test]
fn interview_reframing_opens_again_only_for_a_new_entry_after_completed_work() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let first = store
        .add_message(&conversation, "user", "First goal")
        .unwrap();
    let turn = orchestrator_turn(&store, &conversation, first.seq);
    store
        .record_interview_reframing(&conversation, &turn, &reframing_result("First"))
        .unwrap();
    finish(&store, &turn);
    store
        .interview_summary(&conversation, "First scope", first.seq)
        .unwrap();
    store.confirm_scope_for_test(&conversation);
    let run = store.create_scope(&conversation, "First goal").unwrap();
    let tasks = store
        .add_plan(
            &conversation,
            &[serde_json::json!({"id":"implementation","title":"Implementation","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Deliver behavior","change_kind": "code", "kind":"implementation","reviewer":{"summary": "Inspect behavior"}})],
        )
        .unwrap();
    let plan = &tasks[0].plan_id;
    store.bind_plan_scope(&conversation, plan, &run.id).unwrap();
    store.queue_plan(&conversation, plan).unwrap();
    let context = store
        .add_message(&conversation, "user", "More context")
        .unwrap();
    let turn = orchestrator_turn(&store, &conversation, context.seq);
    assert!(
        store
            .interview_reframing_boundary(&conversation, &turn)
            .unwrap()
            .is_none(),
        "no interview is open while the work runs"
    );
    assert!(
        store
            .record_interview_reframing(&conversation, &turn, &reframing_result("Late"))
            .is_err()
    );
    finish(&store, &turn);
    store.set_plan_status(plan, "queued", "approved").unwrap();

    let next = store
        .add_message(&conversation, "user", "Next goal")
        .unwrap();
    let turn = orchestrator_turn(&store, &conversation, next.seq);
    let boundary = store
        .interview_reframing_boundary(&conversation, &turn)
        .unwrap()
        .unwrap();
    assert!(!boundary.already_recorded);
    assert_eq!(boundary.source_seq, next.seq);
    assert_eq!(boundary.source_message_seqs, [next.seq]);
    assert!(
        store
            .active_interview_reframing(&conversation)
            .unwrap()
            .is_none()
    );
    store
        .record_interview_reframing(&conversation, &turn, &reframing_result("Second"))
        .unwrap();
    let events = reframings(&store, &conversation);
    assert_eq!(events.len(), 2);
    assert_ne!(
        events[0].payload["entry_seq"],
        events[1].payload["entry_seq"]
    );
    assert_eq!(events[1].payload["source_text"], "Next goal");
}

#[test]
fn interview_reframing_leaves_legacy_interviews_with_questions_or_scope_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let store = Store::open(&path).unwrap();
    let mut conversations = Vec::new();
    for progress in ["none", "question", "scope"] {
        let conversation = store.create_conversation(progress).unwrap().id;
        let request = store
            .add_message(&conversation, "user", "Original request")
            .unwrap();
        match progress {
            "question" => store
                .ask_interview_question(
                    &conversation,
                    &serde_json::from_value(serde_json::json!({
                        "id":"q1","context":"Context","question":"Which?",
                        "options":[{"label":"A","description":"One"},{"label":"B","description":"Two"}]
                    }))
                    .unwrap(),
                )
                .unwrap(),
            "scope" => store
                .interview_summary(&conversation, "Scope", request.seq)
                .unwrap(),
            _ => {}
        }
        conversations.push((conversation, progress == "none"));
    }
    as_legacy(&store);
    drop(store);
    let store = Store::open(&path).unwrap();
    for (conversation, eligible) in conversations {
        let latest = store
            .add_message(&conversation, "user", "One more detail")
            .unwrap();
        let turn = orchestrator_turn(&store, &conversation, latest.seq);
        let boundary = store
            .interview_reframing_boundary(&conversation, &turn)
            .unwrap();
        assert_eq!(boundary.is_some(), eligible, "{conversation}");
        assert_eq!(
            store
                .record_interview_reframing(&conversation, &turn, &reframing_result("Reframed"))
                .is_ok(),
            eligible
        );
        assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
    }
}

#[test]
fn interview_reframing_on_an_existing_database_keeps_exact_fields_and_the_original_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let image = dir.path().join("sketch.png");
    std::fs::write(&image, crate::lean::content::valid_png_fixture()).unwrap();
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let request = format!("  Original 👩‍💻 request\n{}", "detail ".repeat(20_000));
    let message = store
        .add_message_with_images(&conversation, "user", &request, &[image])
        .unwrap();
    as_legacy(&store);
    drop(store);

    let store = Store::open(&path).unwrap();
    let turn = orchestrator_turn(&store, &conversation, message.seq);
    let long = format!("  # Reframed e\u{301}\n\n{}\n", "work ".repeat(20_000));
    store
        .record_interview_reframing(&conversation, &turn, &reframing_result(&long))
        .unwrap();
    let stored: i64 = store
        .db()
        .query_row(
            "SELECT length(payload) FROM events WHERE kind='interview_reframing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(stored < 4096, "event row grew to {stored} bytes");
    drop(store);

    let store = Store::open(&path).unwrap();
    let pending = store.pending_interview_reframings(&conversation).unwrap();
    assert_eq!(pending.len(), 1);
    let payload = &pending[0].payload;
    assert_eq!(
        (pending[0].state.as_str(), pending[0].origin_turn.as_str()),
        ("pending", turn.as_str())
    );
    assert_eq!(payload["reframed_request"], long);
    assert_eq!(payload["expert_contrast"], "Experts measure first");
    assert_eq!(payload["rawest_material"], "Raw logs only");
    assert_eq!(payload["methods_and_tools"], "Benchmark and trace");
    assert_eq!(
        payload["independent_evidence"],
        "Independent evidence unavailable"
    );
    assert_eq!(payload["source_text"], request);
    assert_eq!(payload["source_boundary"], message.seq);
    assert_eq!(payload["source_messages"][0]["text"], request);
    assert_eq!(
        payload["source_messages"][0]["images"][0]["name"],
        "sketch.png"
    );
    assert_eq!(&reframings(&store, &conversation)[0].payload, payload);

    // Later phases and answers leave the one record pageable and shown once.
    store
        .add_message(&conversation, "user", "Interview answer: yes")
        .unwrap();
    store
        .append_event(
            &conversation,
            None,
            None,
            "workflow",
            &serde_json::json!({"phase":"planning","summary":""}),
        )
        .unwrap();
    let (mut view, mut after, mut found) = (crate::lean::tui::view::View::default(), 0, 0);
    loop {
        let page = store.history_page(&conversation, after, 1).unwrap();
        for event in &page.events {
            found += usize::from(event.kind == "interview_reframing");
            view.apply(&serde_json::to_value(event).unwrap());
        }
        after = page.next_after.unwrap_or(after);
        if !page.has_more {
            break;
        }
    }
    assert_eq!(found, 1);
    let shown: Vec<_> = view
        .cards
        .iter()
        .filter_map(|card| match card {
            crate::lean::tui::view::TranscriptCard::System { title, text, .. }
                if title == "Interview reframing" =>
            {
                Some(text)
            }
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].ends_with(&format!("Reframed request\n{long}")));
}

#[test]
fn interview_reframing_failed_write_leaves_no_partial_state() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let request = store.add_message(&conversation, "user", "Request").unwrap();
    let turn = orchestrator_turn(&store, &conversation, request.seq);
    let files = || {
        std::fs::read_dir(dir.path().join("session-content"))
            .unwrap()
            .count()
    };
    let before = files();
    // The handoff is the last write, after the result and the event.
    store
        .db()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON interview_reframings BEGIN SELECT RAISE(ABORT,'injected'); END;",
        )
        .unwrap();
    let result = reframing_result("Reframed");
    let error = store
        .record_interview_reframing(&conversation, &turn, &result)
        .unwrap_err();
    assert!(error.to_string().contains("injected"), "{error}");
    let results = || -> i64 {
        store
            .db()
            .query_row("SELECT COUNT(*) FROM agent_results", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(results(), 0);
    assert!(reframings(&store, &conversation).is_empty());
    assert_eq!(files(), before);
    // The generic path cannot save a result without its event and handoff.
    assert!(store.save_turn_result(&turn, &result).is_err());
    assert_eq!(results(), 0);

    store.db().execute_batch("DROP TRIGGER refuse;").unwrap();
    store
        .record_interview_reframing(&conversation, &turn, &result)
        .unwrap();
    store.save_turn_result(&turn, &result).unwrap();
    assert_eq!((results(), reframings(&store, &conversation).len()), (1, 1));
}

#[test]
fn interview_reframing_handoff_completes_with_the_write_that_applies_its_result() {
    let question: crate::lean::interview::Question = serde_json::from_value(serde_json::json!({
        "id":"q","context":"c","question":"Which?","options":[{"label":"A"},{"label":"B"}]
    }))
    .unwrap();
    for requirements in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap().id;
        let request = store.add_message(&conversation, "user", "Request").unwrap();
        let origin = orchestrator_turn(&store, &conversation, request.seq);
        store
            .record_interview_reframing(&conversation, &origin, &reframing_result("Reframed"))
            .unwrap();
        finish(&store, &origin);
        let fresh = orchestrator_turn(&store, &conversation, request.seq);
        let entry = store.pending_interview_reframings(&conversation).unwrap()[0].entry_seq;
        store
            .bind_interview_reframing(&conversation, entry, &fresh, "fresh")
            .unwrap();
        finish(&store, &fresh);
        if requirements {
            store
                .interview_summary(&conversation, "Goal", request.seq)
                .unwrap();
        } else {
            store
                .ask_interview_question(&conversation, &question)
                .unwrap();
        }
        assert!(
            store
                .pending_interview_reframings(&conversation)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn interview_reframing_handoff_binds_one_fresh_session_and_recovers_an_abandoned_claim() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let request = store.add_message(&conversation, "user", "Request").unwrap();
    let origin = orchestrator_turn(&store, &conversation, request.seq);
    store.set_session(&origin, "origin").unwrap();
    store
        .record_interview_reframing(&conversation, &origin, &reframing_result("Reframed"))
        .unwrap();
    let entry = store.pending_interview_reframings(&conversation).unwrap()[0].entry_seq;
    let bind = |turn: &str, session: &str| {
        store.bind_interview_reframing(&conversation, entry, turn, session)
    };
    let complete = |turn: &str, session: &str| {
        store.complete_interview_reframing(&conversation, entry, turn, session)
    };
    assert!(bind(&origin, "origin").is_err());
    finish(&store, &origin);
    let first = orchestrator_turn(&store, &conversation, request.seq);
    assert!(bind(&first, "origin").is_err(), "the session must be fresh");
    assert!(complete(&first, "one").is_err(), "nothing is bound yet");
    bind(&first, "one").unwrap();
    bind(&first, "one").unwrap();
    assert!(bind(&first, "two").is_err());
    let second = orchestrator_turn(&store, &conversation, request.seq);
    assert!(bind(&second, "two").is_err(), "the claim is still running");
    finish(&store, &first);
    bind(&second, "two").unwrap();
    assert!(complete(&first, "one").is_err());
    let claimed = &store.pending_interview_reframings(&conversation).unwrap()[0];
    assert_eq!(claimed.claimed_turn.as_deref(), Some(second.as_str()));
    complete(&second, "two").unwrap();
    complete(&second, "two").unwrap();
    assert!(bind(&second, "two").is_err());
    assert!(
        store
            .pending_interview_reframings(&conversation)
            .unwrap()
            .is_empty()
    );
}

/// The store of a session whose scope waits for a confirmation, and the id of
/// that question.
fn scope_with_agents() -> (tempfile::TempDir, Store, String, String) {
    use crate::lean::tasks::{OptionalAgent, SuggestedAgent};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let request = store.add_message(&conversation, "user", "Fix the retry");
    let suggested = [SuggestedAgent {
        agent: OptionalAgent::Testing,
        reason: "Retries overlap".into(),
    }];
    let requirements = Requirements {
        agents: &suggested,
        ..requirements("Fix the retry", "Retry")
    };
    let seq = request.unwrap().seq;
    store
        .record_requirements(&conversation, &requirements, seq)
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let events = store.events_since(&conversation, 0, 100).unwrap();
    let asked = events
        .iter()
        .find(|event| event.kind == "scope_confirmation_requested")
        .unwrap();
    let suggested = serde_json::json!([{"agent": "testing", "reason": "Retries overlap"}]);
    assert_eq!(asked.payload["agents"], suggested);
    let question = asked.payload["question"]["id"].as_str().unwrap().to_owned();
    (dir, store, conversation, question)
}

#[test]
fn a_scope_is_confirmed_together_with_its_agents() {
    use crate::lean::tasks::{AgentSet, OptionalAgent};
    let suggested = AgentSet::NONE.with(OptionalAgent::Testing);
    let chosen = AgentSet::NONE.with(OptionalAgent::StaticChecks);
    for (agents, expected) in [
        (String::new(), suggested),
        (format!("\nAgents: {chosen}"), chosen),
        ("\nAgents: none".to_owned(), AgentSet::NONE),
    ] {
        let (_dir, store, conversation, question) = scope_with_agents();
        let answer = format!("Interview answer ({question})\nAnswer: Confirm scope{agents}");
        store.add_message(&conversation, "user", &answer).unwrap();
        assert!(store.workflow(&conversation).unwrap().planning());
        assert_eq!(store.agents(&conversation).unwrap(), expected, "{agents}");
    }
}

#[test]
fn an_unknown_agent_leaves_the_scope_unconfirmed() {
    let (_dir, store, conversation, question) = scope_with_agents();
    let answer =
        format!("Interview answer ({question})\nAnswer: Confirm scope\nAgents: testing, linter");
    let error = store
        .add_message(&conversation, "user", &answer)
        .unwrap_err();
    assert!(
        error.to_string().contains("unknown agent `linter`"),
        "{error}"
    );
    assert_eq!(store.workflow(&conversation).unwrap().phase, "interview");
}
