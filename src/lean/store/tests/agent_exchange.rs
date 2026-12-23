use super::*;
use crate::lean::turn_result::TurnResult;
use serde_json::json;

fn fixture() -> (tempfile::TempDir, Store, String, Task, Turn) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let mut task = store.add_plan(&conversation,&[json!({"id":"local","title":"Local change","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Expose an API","change_kind": "code", "kind":"implementation","outputs":["api"],"reviewer":{"summary": "Inspect API"}})]).unwrap().remove(0);
    task.round = 1;
    task.status = "working".into();
    store.update_task(&task).unwrap();
    let turn = store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "fixture",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    (dir, store, conversation, task, turn)
}

#[test]
fn questions_are_durable_idempotent_and_scoped() {
    let (dir, store, conversation, _, turn) = fixture();
    let id = store
        .ask_agent_question(&conversation, &turn.id, "api", "Which error type?")
        .unwrap();
    assert_eq!(
        store
            .ask_agent_question(&conversation, &turn.id, "api", "Which error type?")
            .unwrap(),
        id
    );
    assert!(
        store
            .ask_agent_question(&conversation, &turn.id, "api", "Different question")
            .is_err()
    );
    assert!(store.agent_question("other", &id, None).is_err());
    assert!(
        store
            .agent_question(&conversation, &id, Some("other"))
            .is_err()
    );
    drop(store);
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(
        store
            .agent_question(&conversation, &id, Some(&turn.id))
            .unwrap()["state"],
        "pending"
    );
    store
        .answer_agent_question(&conversation, &id, "Use the existing error type")
        .unwrap();
    store
        .answer_agent_question(&conversation, &id, "Use the existing error type")
        .unwrap();
    assert!(
        store
            .answer_agent_question(&conversation, &id, "Use another type")
            .is_err()
    );
}

#[test]
fn a_turn_ending_without_waiting_closes_its_open_questions() {
    let (_dir, store, conversation, _, turn) = fixture();
    let answered = store
        .ask_agent_question(&conversation, &turn.id, "api", "Which error type?")
        .unwrap();
    store
        .answer_agent_question(&conversation, &answered, "The existing one")
        .unwrap();
    let open = store
        .ask_agent_question(&conversation, &turn.id, "scope", "Is the revision applied?")
        .unwrap();
    let deferred = store
        .ask_agent_question(&conversation, &turn.id, "user", "May I widen the scope?")
        .unwrap();
    store
        .defer_question_to_user(&conversation, &deferred, "Needs the user")
        .unwrap();

    assert_eq!(store.invalidate_open_questions(&turn.id).unwrap(), 2);
    let state = |id: &str| store.agent_question(&conversation, id, None).unwrap()["state"].clone();
    assert_eq!(state(&answered), "answered");
    assert_eq!(state(&open), "invalidated");
    assert_eq!(state(&deferred), "invalidated");
    let error = store
        .answer_agent_question(&conversation, &open, "Yes")
        .unwrap_err();
    assert!(error.to_string().contains("invalidated"), "{error}");
}

#[test]
fn a_restart_resumes_a_cli_wait_but_not_a_task_waiting_for_its_answer() {
    let (_dir, store, conversation, mut task, turn) = fixture();
    let request = store
        .ask_agent_question(&conversation, &turn.id, "scope", "May I widen the scope?")
        .unwrap();
    store
        .defer_question_to_user(&conversation, &request, "Needs the user")
        .unwrap();
    task.status = "waiting".into();
    task.feedback = Some(json!({"round": task.round, "waiting_request": request}));
    store.update_task(&task).unwrap();
    assert_eq!(
        store
            .requeue_after_restart(&conversation, &task.plan_id)
            .unwrap(),
        0
    );
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "waiting"
    );
    // A task waiting for a CLI login names no question and tries again.
    task.feedback = None;
    store.update_task(&task).unwrap();
    assert_eq!(
        store
            .requeue_after_restart(&conversation, &task.plan_id)
            .unwrap(),
        1
    );
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "queued"
    );
}

#[test]
fn the_accepted_plan_is_the_latest_one_the_user_accepted() {
    let (_dir, store, conversation, _, _) = fixture();
    let spec = json!({"id":"next","title":"Next","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Go on","change_kind": "none", "kind":"analysis","reviewer":{"summary": "Check"}});
    let first = store
        .add_plan(&conversation, std::slice::from_ref(&spec))
        .unwrap()[0]
        .plan_id
        .clone();
    store.queue_plan(&conversation, &first).unwrap();
    assert_eq!(
        store.accepted_plan(&conversation).unwrap(),
        Some(first.clone())
    );
    // A newer draft the user has not accepted does not replace it.
    store.add_plan(&conversation, &[spec]).unwrap();
    assert_eq!(store.accepted_plan(&conversation).unwrap(), Some(first));
}

#[test]
fn answering_a_checkpoint_resumes_only_its_owner() {
    let (_dir, store, conversation, mut task, turn) = fixture();
    let id = store
        .ask_agent_question(&conversation, &turn.id, "api", "Which error type?")
        .unwrap();
    task.status = "waiting".into();
    task.feedback = Some(json!({"round":task.round,"waiting_request":id}));
    store.update_task(&task).unwrap();
    store
        .answer_agent_question(&conversation, &id, "Use the existing type")
        .unwrap();
    let resumed = store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(resumed.status, "queued");
    assert!(resumed.verdict.is_none());
}

#[test]
fn a_submission_is_recorded_once_before_acknowledgement() {
    let (_dir, store, _, task, turn) = fixture();
    let result = TurnResult::Completed {
        summary: "API defined".into(),
        report: "Result".into(),
        commit_message: String::new(),
        selection: None,
    };
    store.save_turn_result(&turn.id, &result).unwrap();
    store.save_turn_result(&turn.id, &result).unwrap();
    assert!(
        store
            .save_turn_result(
                &turn.id,
                &TurnResult::Report {
                    blocker: false,
                    text: "changed".into(),
                    addressed: None,
                    audit_response: None,
                }
            )
            .is_err()
    );
    assert_eq!(
        store.completed_worker_report(&task.id, 1).unwrap(),
        Some((1, "Result".into()))
    );
    let count: i64 = store
        .db()
        .query_row("SELECT count(*) FROM agent_results", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn a_dependent_receives_the_summary_of_its_dependency_not_its_report() {
    let (_dir, store, conversation, mut producer, turn) = fixture();
    store
        .save_turn_result(
            &turn.id,
            &TurnResult::Completed {
                summary: "Defined Result<T, Error> in src/api.rs".into(),
                report: "PRIVATE REPORT".into(),
                commit_message: String::new(),
                selection: None,
            },
        )
        .unwrap();
    producer.status = "approved".into();
    store.update_task(&producer).unwrap();
    let spec: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"consumer","title":"Use API","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Use API","change_kind": "code", "kind":"implementation","depends_on":["local"]})).unwrap();
    let inputs = store.dependency_inputs(&producer.plan_id, &spec).unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].id, "local");
    assert!(
        inputs[0]
            .report
            .ends_with("Defined Result<T, Error> in src/api.rs")
    );
    assert!(inputs[0].report.contains("read_dependency_result"));
    assert!(inputs[0].report.contains(&producer.id));
    assert!(!inputs[0].report.contains("PRIVATE"));
    assert_eq!(
        store
            .messages_by(&conversation, "runtime", 0)
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn a_dependency_without_a_structured_completion_cannot_supply_a_summary() {
    let (_dir, store, _conversation, mut producer, _turn) = fixture();
    producer.status = "approved".into();
    producer.report = Some("\nDefined the API\n\nPRIVATE REPORT".into());
    store.update_task(&producer).unwrap();
    let spec: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"consumer","title":"Use API","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Use API","change_kind": "code", "kind":"implementation","depends_on":["local"]})).unwrap();
    assert!(store.dependency_inputs(&producer.plan_id, &spec).is_err());
}

#[test]
fn checkpoint_and_reply_are_safe_in_either_order() {
    for answer_first in [true, false] {
        let (_dir, store, conversation, mut task, turn) = fixture();
        let request = store
            .ask_agent_question(&conversation, &turn.id, "api", "Which API?")
            .unwrap();
        task.feedback = Some(json!({"waiting_request":request,"resume_role":"reviewer"}));
        store.update_task(&task).unwrap();
        if answer_first {
            store
                .answer_agent_question(&conversation, &request, "Existing API")
                .unwrap();
        }
        let state = store.park_task_for_question(&task, &request).unwrap();
        assert_eq!(state, if answer_first { "queued" } else { "waiting" });
        if !answer_first {
            store
                .answer_agent_question(&conversation, &request, "Existing API")
                .unwrap();
        }
        let resumed = store.task_by_id(&task.id).unwrap().unwrap();
        assert_eq!(resumed.status, "queued");
        assert_eq!(resumed.feedback.unwrap()["resume_role"], "reviewer");
    }
}

#[test]
fn awaiting_user_preserves_checkpoint_until_an_answer_arrives() {
    let (dir, store, conversation, mut task, turn) = fixture();
    let request = store
        .ask_agent_question(&conversation, &turn.id, "scope", "May scope expand?")
        .unwrap();
    store
        .defer_question_to_user(&conversation, &request, "User approval is required")
        .unwrap();
    task.feedback = Some(json!({"waiting_request":request}));
    store.update_task(&task).unwrap();
    assert_eq!(
        store.park_task_for_question(&task, &request).unwrap(),
        "waiting"
    );
    assert_eq!(
        store
            .agent_question(&conversation, &request, Some(&turn.id))
            .unwrap()["state"],
        "awaiting_user"
    );
    drop(store);
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(
        store
            .agent_question(&conversation, &request, Some(&turn.id))
            .unwrap()["state"],
        "awaiting_user"
    );
    assert_eq!(
        store
            .task_by_id(&task.id)
            .unwrap()
            .unwrap()
            .feedback
            .unwrap()["waiting_request"],
        request
    );
    store
        .answer_agent_question(&conversation, &request, "Keep the accepted scope")
        .unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "queued"
    );
}

#[test]
fn acknowledged_worker_result_is_reused_after_interruption() {
    let (_dir, store, _, task, turn) = fixture();
    store
        .save_turn_result(
            &turn.id,
            &TurnResult::Completed {
                summary: "Done".into(),
                report: "API defined".into(),
                commit_message: String::new(),
                selection: None,
            },
        )
        .unwrap();
    store.interrupt_unfinished_tasks().unwrap();
    let recovered = store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(recovered.status, "queued");
    assert_eq!(
        recovered.feedback.as_ref().unwrap()["resume_role"],
        "reviewer"
    );
    assert_eq!(
        store.completed_task_output(&recovered).unwrap()["report"],
        "API defined"
    );
    assert!(recovered.report.as_ref().unwrap().contains("API defined"));
    store.interrupt_unfinished_tasks().unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().report,
        recovered.report
    );
}

#[test]
fn input_changes_invalidate_questions_without_leaking_them_into_the_new_turn() {
    let (_dir, store, conversation, task, turn) = fixture();
    let _run = store.create_scope(&conversation, "Local inputs").unwrap();
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=0 WHERE task_id=?1",
            rusqlite::params![task.id],
        )
        .unwrap();
    let request = store
        .ask_agent_question(&conversation, &turn.id, "api", "Which API?")
        .unwrap();
    store
        .defer_question_to_user(&conversation, &request, "Awaiting choice")
        .unwrap();
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=generation+1 WHERE task_id=?1",
            [&task.id],
        )
        .unwrap();
    assert_eq!(
        store
            .agent_question(&conversation, &request, Some(&turn.id))
            .unwrap()["state"],
        "invalidated"
    );
    assert!(
        store
            .answer_agent_question(&conversation, &request, "Old answer")
            .is_err()
    );
    let next = store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "fixture",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    assert!(store.local_questions(&next.id).unwrap().is_empty());
    assert!(
        store
            .agent_question(&conversation, &request, Some(&next.id))
            .is_err()
    );
}

#[test]
fn unknown_question_ids_are_actionable_and_cannot_cross_conversations() {
    let (_dir, store, conversation, _, turn) = fixture();
    let text = "Please provide the reviewed delivery revision";
    let error = store
        .agent_question(&conversation, text, Some(&turn.id))
        .unwrap_err()
        .to_string();
    assert!(error.contains("request ID the agent's question message names"));
    let error = store
        .answer_agent_question(&conversation, text, "Answer")
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown question ID"));
    let id = store
        .ask_agent_question(&conversation, &turn.id, "revision", "Which revision?")
        .unwrap();
    assert!(
        store
            .answer_agent_question("other", &id, "Answer")
            .unwrap_err()
            .to_string()
            .contains("unknown question ID")
    );
    assert_eq!(
        store
            .agent_question(&conversation, &id, Some(&turn.id))
            .unwrap()["state"],
        "pending"
    );
    store
        .db()
        .execute(
            "UPDATE agent_questions SET state='invalidated' WHERE id=?1",
            [&id],
        )
        .unwrap();
    assert!(
        store
            .answer_agent_question(&conversation, &id, "Answer")
            .unwrap_err()
            .to_string()
            .contains("invalidated")
    );
}

#[test]
fn a_closing_task_also_receives_the_summaries_of_earlier_checks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let task = |id: &str, kind: &str, depends: &[&str]| json!({"id":id,"title":id,"acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","change_kind": "none", "kind":kind,"depends_on":depends,"reviewer":{"summary": "f"}});
    let mut gate = task("gate", "testing", &["audit", "lint", "context"]);
    gate["quality_gate"] = json!(true);
    let tasks = store
        .add_plan(
            &conversation,
            &[
                task("writer", "implementation", &[]),
                task("context", "context", &["writer"]),
                task("audit", "security_performance", &["writer"]),
                task("lint", "code_quality", &["writer"]),
                gate,
            ],
        )
        .unwrap();
    for mut task in tasks.clone() {
        task.status = "approved".into();
        task.report = Some(format!("{} finished", task.spec["id"].as_str().unwrap()));
        store.update_task(&task).unwrap();
        store.test_completion(&task, task.report.as_deref().unwrap());
    }
    let plan = &tasks[0].plan_id;
    let ids = |spec: serde_json::Value| -> Vec<String> {
        let spec: crate::lean::tasks::TaskContract = serde_json::from_value(spec).unwrap();
        store
            .dependency_inputs(plan, &spec)
            .unwrap()
            .into_iter()
            .map(|input| input.id)
            .collect()
    };
    assert_eq!(
        ids(task("delivery", "delivery", &["gate"])),
        ["gate", "audit", "lint"]
    );
    assert_eq!(
        ids(task("after-gate", "writing", &["gate"])),
        ["gate", "audit", "lint"]
    );
    assert_eq!(
        ids(task("consumer", "implementation", &["audit"])),
        ["audit"]
    );
}

#[test]
fn answered_question_waits_for_its_specific_dependency_before_queueing_once() {
    let (_dir, store, conversation, mut task, turn) = fixture();
    let dependency = crate::id();
    store.db().execute("INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,1,'{\"id\":\"dependency\"}','working',0)",params![dependency,conversation,task.plan_id]).unwrap();
    let request = store
        .ask_agent_question(
            &conversation,
            &turn.id,
            "dependency",
            "Need dependency output",
        )
        .unwrap();
    task.feedback = Some(json!({"waiting_request":request}));
    store.update_task(&task).unwrap();
    let answer = store
        .answer_agent_with_disposition(
            &conversation,
            &request,
            "Wait for the result",
            "wait_for_dependency",
            &dependency,
        )
        .unwrap();
    assert_eq!(answer["disposition"], "wait_for_dependency");
    assert_eq!(answer["released"], false);
    assert_eq!(
        store.park_task_for_question(&task, &request).unwrap(),
        "waiting"
    );
    store.refresh_answer_waits(&conversation).unwrap();
    assert_eq!(
        store.requeue_plan(&conversation, &task.plan_id).unwrap(),
        1,
        "only the independent dependency can be queued"
    );
    store
        .requeue_after_restart(&conversation, &task.plan_id)
        .unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "waiting"
    );
    assert!(
        store
            .answer_agent_with_disposition(
                &conversation,
                &request,
                "Wait for the result",
                "continue",
                ""
            )
            .is_err()
    );
    store
        .db()
        .execute(
            "UPDATE tasks SET status='approved' WHERE id=?1",
            [&dependency],
        )
        .unwrap();
    store.refresh_answer_waits(&conversation).unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "queued"
    );
    store
        .db()
        .execute("UPDATE tasks SET status='waiting' WHERE id=?1", [&task.id])
        .unwrap();
    store.refresh_answer_waits(&conversation).unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "waiting",
        "a consumed release never requeues again"
    );
}

#[test]
fn a_wait_on_a_rejected_revision_can_be_superseded_without_losing_the_answer() {
    let (_dir, store, conversation, task, turn) = fixture();
    let request = store
        .ask_agent_question(&conversation, &turn.id, "revision", "Which correction?")
        .unwrap();
    let revision: PlanRevision = serde_json::from_value(json!({
        "plan":task.plan_id, "base_revision":0,"reason":"Clarify scope","tasks":[],"retire":[]
    }))
    .unwrap();
    let (rejected, _) = store
        .reserve_revision_job(&conversation, "first", &revision)
        .unwrap();
    let first = store
        .answer_agent_with_disposition(
            &conversation,
            &request,
            "Wait for first",
            "wait_for_revision",
            &rejected,
        )
        .unwrap();
    assert_eq!(
        store.park_task_for_question(&task, &request).unwrap(),
        "waiting"
    );
    store
        .finish_revision_job(&rejected, &Err(crate::invalid("review rejected")))
        .unwrap();
    let disposition = store.agent_question(&conversation, &request, None).unwrap();
    assert_eq!(disposition["supersede_receipt"], first["receipt"]);
    let old_receipt: String = serde_json::from_value(first["receipt"].clone()).unwrap();
    assert_eq!(
        store
            .agent_answer_recovery(&conversation, &request)
            .unwrap(),
        Some(json!({"supersede_receipt":old_receipt,"rejected_revision":rejected}))
    );
    let (replacement, _) = store
        .reserve_revision_job(&conversation, "second", &revision)
        .unwrap();
    assert!(
        store
            .answer_agent_from_turn(
                &conversation,
                &request,
                "Wait for second",
                "wait_for_revision",
                &replacement,
                None,
                Some("wrong")
            )
            .is_err()
    );
    let answer = store
        .answer_agent_from_turn(
            &conversation,
            &request,
            "Wait for second",
            "wait_for_revision",
            &replacement,
            None,
            Some(&old_receipt),
        )
        .unwrap();
    assert_ne!(answer["receipt"], first["receipt"]);
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "waiting"
    );
    let saved: String = store
        .db()
        .query_row(
            "SELECT answer FROM agent_answer_history WHERE request=?1",
            [&request],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, "Wait for first");
    store.finish_revision_job(&replacement, &Ok(())).unwrap();
    store.refresh_answer_waits(&conversation).unwrap();
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().status,
        "queued"
    );
}

#[test]
fn runtime_error_text_and_feedback_do_not_become_worker_completions() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let specs = [
        serde_json::json!({"id":"failed","title":"Failed CLI","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect", "change_kind":"none","kind":"analysis","reviewer":{"summary":"Check actual evidence"}}),
    ];
    let mut task = store.add_plan(&conversation.id, &specs).unwrap().remove(0);
    task.round = 1;
    task.status = "waiting".into();
    task.report = Some("[waiting] worker exited: login required".into());
    task.feedback = Some(serde_json::json!({"resume_role":"reviewer", "carried_from":task.id}));
    store.update_task(&task).unwrap();
    assert!(matches!(
        store.completed_task_output(&task),
        Err(crate::Error::Sql(rusqlite::Error::QueryReturnedNoRows))
    ));
    assert!(store.task_summary(&task).is_err());
    assert_eq!(
        store.task_by_id(&task.id).unwrap().unwrap().report,
        task.report
    );
}

#[test]
fn delivered_receipts_are_scoped_and_failure_artifacts_remain_in_history() {
    let (_dir, store, conversation, _task, turn) = fixture();
    let request = store
        .ask_agent_question(&conversation, &turn.id, "scope", "Which scope?")
        .unwrap();
    let receipt = store
        .answer_agent_with_disposition(&conversation, &request, "Approved scope", "continue", "")
        .unwrap();
    let other = store.create_conversation("other").unwrap();
    assert!(
        store
            .answer_agent_with_disposition(&other.id, &request, "Approved scope", "continue", "")
            .is_err()
    );
    assert_eq!(
        store
            .answer_agent_with_disposition(
                &conversation,
                &request,
                "Approved scope",
                "continue",
                ""
            )
            .unwrap(),
        receipt
    );
    let command = "__runtime_preflight project config state";
    let artifact = store.add_message(&conversation, "user", command).unwrap();
    store
        .classify_preflight_failure(
            &conversation,
            artifact.seq,
            "old dispatcher fell through to chat",
        )
        .unwrap();
    assert!(
        !store
            .messages_by(&conversation, "user", 0)
            .unwrap()
            .iter()
            .any(|m| m.seq == artifact.seq)
    );
    assert!(
        !store
            .messages_after(&conversation, 0)
            .unwrap()
            .iter()
            .any(|m| m.seq == artifact.seq)
    );
    let original: String = store
        .db()
        .query_row(
            "SELECT text FROM messages WHERE seq=?1",
            [artifact.seq as i64],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(store.content.decode(&original).unwrap(), command);
    assert!(
        store
            .events_since(&conversation, 0, 100)
            .unwrap()
            .iter()
            .any(|e| e.kind == "message_classified")
    );
}

#[test]
fn planning_and_comment_stages_accept_only_messages_for_their_selected_run() {
    let (_directory, store, conversation, _, _) = fixture();
    for role in [crate::lean::PLANNER, crate::lean::COMMENT_ORCHESTRATOR] {
        let turn = store
            .start_turn(&conversation, role, "fixture", 0, None)
            .unwrap();
        let mut message = crate::lean::store::AgentMessage {
            conversation: conversation.clone(),
            plan: None,
            recipient: role.into(),
            operation_id: crate::id(),
            expected_run: Some(turn.id.clone()),
            expected_round: None,
            text: "Keep the selected direction".into(),
            delivery: crate::lean::store::Delivery::Queue,
        };
        let receipt = store.enqueue_agent_message(&message).unwrap();
        assert_eq!(receipt["recipient"], role);
        assert_eq!(
            store.enqueue_agent_message(&message).unwrap()["mail"],
            receipt["mail"]
        );
        message.operation_id = crate::id();
        message.expected_run = None;
        assert!(
            store
                .enqueue_agent_message(&message)
                .unwrap_err()
                .to_string()
                .contains("stale run")
        );
    }
}
