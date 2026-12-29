use super::*;
use crate::lean::turn_result::TurnResult;
use serde_json::json;

fn test_tempdir() -> crate::test_resources::TestDir {
    crate::test_resources::tempdir()
}

fn start_successor(store: &Store, conversation: &str, upto: u64, origin: &str) -> Result<Turn> {
    store.start_turn_with_assignment(
        conversation,
        "orchestrator",
        "fixture",
        upto,
        None,
        None,
        Some(origin),
    )
}

#[test]
fn deleting_a_session_removes_history_and_its_external_content() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let run = store
        .create_scope(&conversation.id, "Remove this recorded goal")
        .unwrap();
    assert_eq!(
        store.conversation_goal(&conversation.id).unwrap(),
        "Remove this recorded goal"
    );
    let task = store
        .add_plan(
            &conversation.id,
            &[json!({"id":"remove-me","title":"Purge","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Remove the stored plan","change_kind":"none","kind":"analysis","reviewer":{"summary":"Check purge"}})],
        )
        .unwrap()
        .remove(0);
    store
        .bind_plan_scope(&conversation.id, &task.plan_id, &run.id)
        .unwrap();
    store
        .add_message(&conversation.id, "user", &"history ".repeat(20_000))
        .unwrap();
    let content_dir = dir.path().join("session-content");
    assert_eq!(std::fs::read_dir(&content_dir).unwrap().count(), 1);
    store.delete_session(&conversation.id).unwrap();
    assert!(store.conversation(&conversation.id).is_err());
    assert!(
        store
            .messages_after(&conversation.id, 0)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .db()
            .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .db()
            .query_row("SELECT COUNT(*) FROM scopes", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(
        store
            .events_since(&conversation.id, 0, 100)
            .unwrap()
            .is_empty()
    );
    assert_eq!(std::fs::read_dir(content_dir).unwrap().count(), 0);
}

#[test]
fn deleting_a_session_cannot_remove_content_from_a_concurrent_message_write() {
    let dir = test_tempdir();
    let store = std::sync::Arc::new(Store::open(&dir.path().join("core.db")).unwrap());
    let deleted = store.create_conversation("/deleted").unwrap();
    let retained = store.create_conversation("/retained").unwrap();
    let content_write = store.content_write.lock().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let deleting_store = std::sync::Arc::clone(&store);
    let deleting_id = deleted.id.clone();
    let delete = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        deleting_store.delete_session(&deleting_id)
    });
    started_rx.recv().unwrap();

    // This is the window that used to let deletion clean up the newly written
    // file before its message row could reference it.
    store
        .add_message_with_content_lock(&retained.id, "user", &"concurrent ".repeat(20_000), &[])
        .unwrap();
    drop(content_write);
    delete.join().unwrap().unwrap();

    let messages = store.messages_after(&retained.id, 0).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "concurrent ".repeat(20_000));
    assert!(store.conversation(&retained.id).is_ok());
}

#[test]
fn deleting_a_session_with_a_running_turn_is_rejected() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    store
        .start_turn(&conversation.id, "orchestrator", "agy", 0, None)
        .unwrap();
    let error = store
        .delete_session(&conversation.id)
        .unwrap_err()
        .to_string();
    assert!(error.contains("stop this session's work"));
    assert!(store.conversation(&conversation.id).is_ok());
}

#[test]
fn large_agent_text_is_kept_out_of_the_sqlite_event_row() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let text = "x".repeat(200_000);
    let seq = store
        .append_event(
            &conversation.id,
            None,
            None,
            "agent",
            &json!({"type": "text", "text": text}),
        )
        .unwrap();
    let stored: String = store
        .db()
        .query_row(
            "SELECT payload FROM events WHERE seq=?1",
            [seq as i64],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        stored.len() < 256,
        "event row grew to {} bytes",
        stored.len()
    );
    let payload: Value = serde_json::from_str(&stored).unwrap();
    assert!(payload["text"]["session_content"].is_object());
    let mut restored = String::new();
    let mut offset = 0;
    loop {
        let chunk = store
            .session_content(&conversation.id, seq, "text", offset)
            .unwrap();
        assert!(chunk.text.len() <= crate::lean::content::CHUNK_BYTES);
        restored.push_str(&chunk.text);
        offset = chunk.next_offset;
        if chunk.done {
            break;
        }
    }
    assert_eq!(restored, text);
}

#[test]
fn running_turns_become_interrupted_on_restart() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    store
        .start_turn(&conversation.id, "orchestrator", "agy", 0, None)
        .unwrap();
    drop(store);
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(
        store.interrupt_running_turns().unwrap(),
        [conversation.id.as_str()]
    );
    let turn = store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Interrupted);
    let events: Vec<_> = store
        .events_since(&conversation.id, 0, 10)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind != "workflow")
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, "turn_finished");
    assert_eq!(events[0].payload["status"], "interrupted");
    assert!(
        events[0].payload["error"]
            .as_str()
            .unwrap()
            .contains("daemon stopped")
    );
    assert!(store.interrupt_running_turns().unwrap().is_empty());
    assert_eq!(
        store.events_since(&conversation.id, 0, 10).unwrap().len(),
        events.len() + 1,
        "the interview's workflow event and the interruption, nothing more"
    );
}

#[test]
fn history_budget_keeps_oversized_first_event_and_continues_from_its_sequence() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let after_setup = store.latest_event_seq(&conversation.id).unwrap();
    let first = store
        .append_event(
            &conversation.id,
            None,
            None,
            "message",
            &json!({"text": "é".repeat(80)}),
        )
        .unwrap();
    let second = store
        .append_event(
            &conversation.id,
            None,
            None,
            "message",
            &json!({"text": "next"}),
        )
        .unwrap();

    let page = store
        .events_since_budget(&conversation.id, after_setup, 10, 8)
        .unwrap();
    assert_eq!(page.len(), 1, "the first event is never dropped for budget");
    assert_eq!(page[0].seq, first);
    assert_eq!(page[0].payload["text"], "é".repeat(80));
    assert_eq!(
        store
            .events_since_budget(&conversation.id, page[0].seq, 10, 8)
            .unwrap()[0]
            .seq,
        second
    );
}

#[test]
fn repeated_events_keep_distinct_sequences_and_exclusive_cursor_order() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let cursor = store.latest_event_seq(&conversation.id).unwrap();
    let payload = json!({"type": "agent_status", "status": "working"});

    let first = store
        .append_event(&conversation.id, None, None, "agent", &payload)
        .unwrap();
    let second = store
        .append_event(&conversation.id, None, None, "agent", &payload)
        .unwrap();

    assert!(second > first, "repeated events remain append-only");
    let events = store.events_since(&conversation.id, cursor, 10).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!((events[0].seq, events[1].seq), (first, second));
    assert_eq!(events[0].payload, payload);
    assert_eq!(events[1].payload, payload);
    let after_first = store.events_since(&conversation.id, first, 10).unwrap();
    assert_eq!(after_first.len(), 1);
    assert_eq!(after_first[0].seq, second);
    assert!(
        store
            .events_since(&conversation.id, second, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn project_identity_metadata_survives_reopen_without_permission_tables() {
    let dir = test_tempdir();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    store
        .record_project_identity("/workspace/project", "git-key")
        .unwrap();
    store
        .record_project_identity("/workspace/project", "git-key")
        .unwrap();
    assert!(
        store
            .record_project_identity("/workspace/project", "other-key")
            .is_err()
    );
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store
            .repository_id("/workspace/project")
            .unwrap()
            .as_deref(),
        Some("git-key")
    );
    let obsolete: i64 = store
        .db()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='trusted_projects'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(obsolete, 0);
}

#[test]
fn restarting_queued_tasks_does_not_invent_reports_or_accumulate_notices() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let mut tasks = store.add_plan(&conversation.id, &[
        json!({"id":"fresh","title":"Fresh","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Run","change_kind": "none", "kind":"analysis"}),
        json!({"id":"legacy","title":"Legacy","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Run","change_kind": "none", "kind":"analysis"}),
        json!({"id":"checkpoint","title":"Checkpoint","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Continue","change_kind": "none", "kind":"analysis"}),
        json!({"id":"working","title":"Working","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Continue","change_kind": "none", "kind":"analysis"}),
        json!({"id":"reviewing","title":"Reviewing","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Continue","change_kind": "none", "kind":"analysis"})
    ]).unwrap();
    for task in &mut tasks {
        task.status = "queued".into();
        store.update_task(task).unwrap();
    }
    tasks[1].report = Some("[interrupted] the daemon stopped while this task ran\n\n".repeat(13));
    tasks[1].feedback = Some(json!({"resume_role":"reviewer"}));
    store.update_task(&tasks[1]).unwrap();
    tasks[2].report = Some("Actual retained worker findings".into());
    store.update_task(&tasks[2]).unwrap();
    for (index, task_status) in [(3, "working"), (4, "reviewing")] {
        tasks[index].status = task_status.into();
        tasks[index].report = Some("Actual work before interruption".into());
        store.update_task(&tasks[index]).unwrap();
    }
    store.interrupt_unfinished_tasks().unwrap();
    let once = store.plan(&tasks[0].plan_id).unwrap();
    assert!(once[0].report.is_none());
    assert!(
        once[1].report.is_none(),
        "{:?}",
        once.iter()
            .map(|t| (&t.spec["id"], &t.report))
            .collect::<Vec<_>>()
    );
    assert!(
        store.completed_task_output(&once[1]).is_err(),
        "runtime notices cannot become worker completions"
    );
    assert!(
        once[2]
            .report
            .as_ref()
            .unwrap()
            .starts_with("Actual retained worker findings")
    );
    assert_eq!(
        once[2].report, tasks[2].report,
        "an untouched queued checkpoint is not an interrupted execution"
    );
    for index in [3, 4] {
        assert_eq!(once[index].status, "queued");
        assert!(
            once[index]
                .report
                .as_ref()
                .unwrap()
                .contains("[interrupted]")
        );
    }
    store.interrupt_unfinished_tasks().unwrap();
    let twice = store.plan(&tasks[0].plan_id).unwrap();
    assert!(twice[0].report.is_none());
    assert!(twice[1].report.is_none());
    for index in [2, 3, 4] {
        assert_eq!(twice[index].report, once[index].report);
    }
}

#[test]
fn interruption_claim_survives_late_finish() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let turn = store
        .start_turn(&conversation.id, "orchestrator", "fixture", 3, None)
        .unwrap();
    store.interrupt_running_turns().unwrap();
    let claim = store
        .interruption_claim_for_turn(&turn.id)
        .unwrap()
        .expect("claim");
    assert_eq!(claim.disposition, "pending");
    assert_eq!(claim.role.as_deref(), Some("orchestrator"));
    assert_eq!(claim.upto_message, Some(3));
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    store
        .finish_turn(&turn.id, TurnStatus::Failed, Some("late"))
        .unwrap();
    store
        .finish_turn(&turn.id, TurnStatus::Cancelled, Some("late"))
        .unwrap();
    assert_eq!(
        store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .status,
        TurnStatus::Interrupted
    );
    store.interrupt_running_turns().unwrap();
    assert_eq!(
        store
            .pending_interruption_claims(&conversation.id)
            .unwrap()
            .len(),
        1
    );
    let succ = start_successor(&store, &conversation.id, 3, &turn.id).unwrap();
    assert!(start_successor(&store, &conversation.id, 3, &turn.id).is_err());
    assert!(store.settle_recovery_successor(&succ.id).unwrap());
    assert_eq!(
        store
            .interruption_claim_for_turn(&turn.id)
            .unwrap()
            .unwrap()
            .disposition,
        "settled"
    );
    assert!(
        store
            .interruption_claim_for_turn(&succ.id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn committed_turn_result_is_reconciled_without_replay() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let turn = store
        .start_turn(&conversation.id, "worker:task", "fixture", 4, None)
        .unwrap();
    let result = TurnResult::Completed {
        summary: "done".into(),
        report: "committed report".into(),
        commit_message: String::new(),
        selection: None,
    };
    store.save_turn_result(&turn.id, &result).unwrap();
    store.interrupt_running_turns().unwrap();
    assert_eq!(
        store
            .last_turn(&conversation.id, "worker:task")
            .unwrap()
            .unwrap()
            .status,
        TurnStatus::Done
    );
    assert!(
        store
            .pending_interruption_claims(&conversation.id)
            .unwrap()
            .is_empty()
    );
    let late = TurnResult::Completed {
        summary: "late".into(),
        report: "late report".into(),
        commit_message: String::new(),
        selection: None,
    };
    assert!(store.save_turn_result(&turn.id, &late).is_err());
    let saved: String = store
        .db()
        .query_row(
            "SELECT result FROM agent_results WHERE turn_id=?1",
            [&turn.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(saved.contains("committed report"));
    assert!(!saved.contains("late report"));
}

#[test]
fn only_completed_turns_prove_delivered_prompt_sections() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    for (hash, status) in [
        ("done", TurnStatus::Done),
        ("interrupted", TurnStatus::Interrupted),
    ] {
        let turn = store
            .start_turn(&conversation.id, "orchestrator", "fixture", 0, None)
            .unwrap();
        store.set_session(&turn.id, "S1").unwrap();
        store
            .append_event(
                &conversation.id,
                Some(&turn.id),
                None,
                "prompt_sections",
                &json!({"section_hashes":[hash]}),
            )
            .unwrap();
        store.finish_turn(&turn.id, status, None).unwrap();
    }
    let seen = store
        .prompt_section_hashes(&conversation.id, "S1")
        .unwrap()
        .unwrap();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["done"]);
}

#[test]
fn explicit_cancellation_is_not_forced_interruption() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let turn = store
        .start_turn(&conversation.id, "orchestrator", "fixture", 0, None)
        .unwrap();
    store
        .record_explicit_cancellation(&conversation.id)
        .unwrap();
    assert!(store.interrupt_running_turns().unwrap().is_empty());
    assert_eq!(
        store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .status,
        TurnStatus::Cancelled
    );
    assert!(
        store
            .interruption_claim_for_turn(&turn.id)
            .unwrap()
            .is_none()
    );
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    assert_eq!(
        store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .status,
        TurnStatus::Cancelled
    );
}

#[test]
fn recovery_successor_persists_its_origin_once() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let origin = store
        .start_turn(&conversation.id, "orchestrator", "fixture", 2, None)
        .unwrap();
    store.interrupt_running_turns().unwrap();
    let successor = start_successor(&store, &conversation.id, 2, &origin.id).unwrap();
    assert_eq!(
        successor.recovery_origin.as_deref(),
        Some(origin.id.as_str())
    );
    assert_eq!(
        store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .recovery_origin
            .as_deref(),
        Some(origin.id.as_str())
    );
    assert!(start_successor(&store, &conversation.id, 2, &origin.id).is_err());
}

#[test]
fn interrupted_steering_and_successors_stay_recoverable_once() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/p").unwrap();
    let origin = store
        .start_turn(&conversation.id, "orchestrator", "fixture", 1, None)
        .unwrap();
    let mail = store
        .add_mail(
            &conversation.id,
            "orchestrator",
            &Mail {
                id: 0,
                sender: "user".into(),
                recipient: "orchestrator".into(),
                kind: "comment".into(),
                text: "steer".into(),
                created_ms: 0,
                delivered_turn: None,
                delivered_ms: None,
                state: "queued".into(),
            },
        )
        .unwrap();
    assert!(
        store
            .mark_steered(&conversation.id, mail.id, &origin.id)
            .unwrap()
    );
    store.interrupt_running_turns().unwrap();
    let pending = store
        .pending_mail(&conversation.id, "orchestrator")
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, mail.id);

    let successor = start_successor(&store, &conversation.id, 1, &origin.id).unwrap();
    store.interrupt_running_turns().unwrap();
    let claims = store.pending_interruption_claims(&conversation.id).unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(
        claims[0].origin_turn_id.as_deref(),
        Some(successor.id.as_str())
    );
    let replaced = store.interruption_claim_for_turn(&origin.id).unwrap();
    assert_eq!(replaced.unwrap().disposition, "settled");

    store
        .record_explicit_cancellation(&conversation.id)
        .unwrap();
    assert!(
        store
            .pending_interruption_claims(&conversation.id)
            .unwrap()
            .is_empty()
    );
    store.delete_session(&conversation.id).unwrap();
}

fn assigned_turn(store: &Store, conversation: &str, task: &str) -> String {
    let assignment = Some(WorkflowAssignment::for_task("task", task));
    let role = format!("worker:{task}");
    store
        .start_turn_with_assignment(conversation, &role, "fixture", 0, None, assignment, None)
        .unwrap()
        .id
}

fn recovery_rows(store: &Store) -> [i64; 3] {
    [
        "turn_assignments",
        "interruption_claims",
        "workflow_cancellations",
    ]
    .map(|table| {
        let count = format!("SELECT COUNT(*) FROM {table}");
        store.db().query_row(&count, [], |row| row.get(0)).unwrap()
    })
}

fn session_with_recovery_rows(store: &Store, project: &str) -> String {
    let conversation = store.create_conversation(project).unwrap().id;
    assigned_turn(store, &conversation, &format!("{project}-interrupted"));
    store.interrupt_running_turns().unwrap();
    let cancelled = assigned_turn(store, &conversation, &format!("{project}-cancelled"));
    store.record_explicit_cancellation(&conversation).unwrap();
    store
        .finish_turn(&cancelled, TurnStatus::Cancelled, None)
        .unwrap();
    conversation
}

#[test]
fn deleting_a_session_removes_only_its_assignments_claims_and_cancellations() {
    let dir = test_tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    session_with_recovery_rows(&store, "/kept");
    let kept = recovery_rows(&store);
    assert!(kept.iter().all(|rows| *rows > 0));
    let deleted = session_with_recovery_rows(&store, "/deleted");

    store.delete_session(&deleted).unwrap();

    assert_eq!(recovery_rows(&store), kept);
}

#[test]
fn deleting_a_session_removes_pending_and_completed_interview_reframings() {
    let dir = test_tempdir();
    let path = dir.path().join("core.db");
    let image = dir.path().join("sketch.png");
    std::fs::write(&image, crate::lean::content::valid_png_fixture()).unwrap();
    let store = Store::open(&path).unwrap();
    let setup = |project: &str, complete: bool| {
        let conversation = store.create_conversation(project).unwrap().id;
        let request = store
            .add_message_with_images(
                &conversation,
                "user",
                &format!("{project} ").repeat(20_000),
                std::slice::from_ref(&image),
            )
            .unwrap();
        let turn = |session| {
            let turn = store
                .start_turn(&conversation, "orchestrator", "fixture", request.seq, None)
                .unwrap();
            store.set_session(&turn.id, session).unwrap();
            turn.id
        };
        let origin = turn("origin");
        store
            .record_interview_reframing(
                &conversation,
                &origin,
                &crate::lean::turn_result::TurnResult::Reframing {
                    expert_contrast: "Experts measure".into(),
                    rawest_material: "Raw logs".into(),
                    methods_and_tools: "Benchmark".into(),
                    independent_evidence: "Unavailable".into(),
                    reframed_request: format!("Reframed {project}"),
                },
            )
            .unwrap();
        store.finish_turn(&origin, TurnStatus::Done, None).unwrap();
        if complete {
            let fresh = turn("fresh");
            let entry = store.pending_interview_reframings(&conversation).unwrap()[0].entry_seq;
            store
                .bind_interview_reframing(&conversation, entry, &fresh, "fresh")
                .unwrap();
            store
                .complete_interview_reframing(&conversation, entry, &fresh, "fresh")
                .unwrap();
            store.finish_turn(&fresh, TurnStatus::Done, None).unwrap();
        }
        (conversation, request.seq)
    };
    let pending = setup("/pending", false).0;
    let completed = setup("/completed", true).0;
    let (retained, retained_request) = setup("/retained", false);
    // One external file referenced from two conversations.
    store
        .db()
        .execute(
            "INSERT INTO messages(conversation_id,author,text,created_ms) SELECT ?1,'user',text,created_ms FROM messages WHERE seq=?2",
            rusqlite::params![pending, retained_request as i64],
        )
        .unwrap();
    store
        .db()
        .execute(
            "INSERT INTO message_images SELECT last_insert_rowid(),image_id,mime_type,bytes,name FROM message_images WHERE message_seq=?1",
            [retained_request as i64],
        )
        .unwrap();
    let count = |sql: &str| -> i64 { store.db().query_row(sql, [], |row| row.get(0)).unwrap() };
    let files = |name: &str| std::fs::read_dir(dir.path().join(name)).unwrap().count();
    assert_eq!(count("PRAGMA foreign_keys"), 1);
    // The request and the five reframing fields of each conversation.
    assert_eq!((files("session-content"), files("image-content")), (18, 3));

    store.delete_session(&pending).unwrap();
    store.delete_session(&completed).unwrap();
    for table in [
        "conversations",
        "interview_reframings",
        "agent_results",
        "turns",
        "messages",
        "message_images",
        "events WHERE kind='interview_reframing'",
        "events WHERE kind='message'",
    ] {
        assert_eq!(
            count(&format!("SELECT COUNT(*) FROM {table}")),
            1,
            "{table}"
        );
    }
    assert_eq!(count("SELECT COUNT(*) FROM pragma_foreign_key_check"), 0);
    assert_eq!((files("session-content"), files("image-content")), (6, 1));

    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.conversation(&pending).is_err());
    let kept = store.pending_interview_reframings(&retained).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].payload["reframed_request"], "Reframed /retained");
    assert_eq!(kept[0].payload["source_text"], "/retained ".repeat(20_000));
    assert_eq!(
        store.messages_after(&retained, 0).unwrap()[0].text,
        "/retained ".repeat(20_000)
    );
    let (_, linked) = store.linked_images(&retained).unwrap().remove(0);
    assert_eq!(
        store.read_image(&linked).unwrap(),
        crate::lean::content::valid_png_fixture()
    );
}
