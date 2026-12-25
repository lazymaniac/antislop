use super::*;
use crate::lean::daemon::SessionActionKind::{ContinueWork, CreatePr};
use serde_json::json;

fn completed(store: &Store, conversation: &str) -> u64 {
    store
        .append_event(
            conversation,
            None,
            None,
            "session_completed",
            &json!({"cleanup_complete":true}),
        )
        .unwrap()
}

fn counts(store: &Store, conversation: &str) -> (i64, i64, i64) {
    store
        .db()
        .query_row(
            "SELECT (SELECT count(*) FROM messages WHERE conversation_id=?1),
                    (SELECT count(*) FROM events WHERE conversation_id=?1),
                    (SELECT count(*) FROM completion_action_receipts WHERE conversation_id=?1)",
            [conversation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

#[test]
fn completion_receipt_failure_rolls_back_enqueue_and_committed_receipt_survives_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let completion = completed(&store, &conversation);
    let operation = crate::id();
    store.db().execute_batch(
        "CREATE TRIGGER reject_receipt BEFORE INSERT ON completion_action_receipts
         WHEN EXISTS(SELECT 1 FROM messages WHERE seq=NEW.message_seq AND conversation_id=NEW.conversation_id)
          AND EXISTS(SELECT 1 FROM events WHERE conversation_id=NEW.conversation_id AND kind='message'
                     AND json_extract(payload,'$.seq')=NEW.message_seq)
         BEGIN SELECT RAISE(FAIL,'injected receipt failure after message and event insertion'); END;"
    ).unwrap();
    let before = counts(&store, &conversation);
    let error = store
        .queue_completion_action(&conversation, completion, ContinueWork, &operation)
        .unwrap_err();
    assert!(error.to_string().contains("injected receipt failure"));
    assert_eq!(counts(&store, &conversation), before);

    store
        .db()
        .execute_batch("DROP TRIGGER reject_receipt")
        .unwrap();
    let receipt = store
        .queue_completion_action(&conversation, completion, ContinueWork, &operation)
        .unwrap();
    assert_eq!(
        counts(&store, &conversation),
        (before.0 + 1, before.1 + 1, 1)
    );
    let events = store.events_since(&conversation, completion, 10).unwrap();
    assert_eq!(events[0].kind, "message");
    assert_eq!(
        events[0].payload,
        json!({"seq":receipt.message,"author":"user","text":ContinueWork.request_text()})
    );
    drop(store);

    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened
            .queue_completion_action(
                &conversation,
                completion,
                ContinueWork,
                &operation.to_uppercase()
            )
            .unwrap(),
        receipt
    );
    for (sequence, action) in [(completion, CreatePr), (completion + 1, ContinueWork)] {
        let error = reopened
            .queue_completion_action(&conversation, sequence, action, &operation)
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("already used for a different completion or action")
        );
    }
    assert_eq!(
        counts(&reopened, &conversation),
        (before.0 + 1, before.1 + 1, 1)
    );
    reopened.delete_session(&conversation).unwrap();
    assert_eq!(counts(&reopened, &conversation), (0, 0, 0));
}

#[test]
fn completion_admission_rechecks_history_and_replay_bypasses_staleness() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("core.db");
    let store = Store::open(&path).unwrap();
    // History arrives through a second connection after the client observes
    // the completion, but before its request reaches the write transaction.
    let other = Store::open(&path).unwrap();
    for (change, rejection) in [
        ("chat", "withdrawn by subsequent user input"),
        ("new completion", "no longer the latest"),
        ("continuation", "already continued"),
    ] {
        for committed in [false, true] {
            let conversation = store.create_conversation("project").unwrap().id;
            let completion = completed(&store, &conversation);
            assert_eq!(store.latest_event_seq(&conversation).unwrap(), completion);
            let operation = crate::id();
            let receipt = committed.then(|| {
                store
                    .queue_completion_action(&conversation, completion, ContinueWork, &operation)
                    .unwrap()
            });
            match change {
                "chat" => {
                    other
                        .add_message(&conversation, "user", "A different goal")
                        .unwrap();
                }
                "new completion" => {
                    completed(&other, &conversation);
                }
                _ => {
                    other.append_event(&conversation, None, None, "session_action_result",
                        &json!({"action":"continue_work","result":{"status":"succeeded","summary":"Continued"}})).unwrap();
                }
            }
            let before = counts(&store, &conversation);
            let error = store
                .queue_completion_action(&conversation, completion, ContinueWork, &crate::id())
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(if committed && change == "continuation" {
                        "withdrawn by subsequent user input"
                    } else {
                        rejection
                    }),
                "{error}"
            );
            if let Some(receipt) = receipt {
                assert_eq!(
                    store
                        .queue_completion_action(
                            &conversation,
                            completion,
                            ContinueWork,
                            &operation
                        )
                        .unwrap(),
                    receipt
                );
            }
            assert_eq!(counts(&store, &conversation), before);
        }
    }
}

#[test]
fn completion_admission_attributes_delayed_legacy_results_to_their_request() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("core.db")).unwrap();
    for (queued_first, direct_result) in [(false, false), (true, false), (false, true)] {
        let conversation = store.create_conversation("project").unwrap().id;
        completed(&store, &conversation);
        let request = store
            .add_message(&conversation, "user", ContinueWork.request_text())
            .unwrap();
        let latest = completed(&store, &conversation);
        let success = json!({"status":"succeeded","summary":"Continued"});
        let append_result = |result| {
            store
                .append_event(
                    &conversation,
                    None,
                    None,
                    "session_action_result",
                    &json!({"action":"continue_work","result":result}),
                )
                .unwrap();
        };
        if queued_first {
            // Queued keeps the old origin pending for a subsequent success.
            append_result(json!({"status":"queued","message":request.seq}));
        }
        append_result(success.clone());
        if direct_result {
            // Once the old request settles, an origin-free result can
            // retire the latest card through the direct-result fallback.
            append_result(success);
            let before = counts(&store, &conversation);
            let error = store
                .queue_completion_action(&conversation, latest, CreatePr, &crate::id())
                .unwrap_err();
            assert!(error.to_string().contains("already continued"), "{error}");
            assert_eq!(counts(&store, &conversation), before);
        } else {
            let before = counts(&store, &conversation);
            let receipt = store
                .queue_completion_action(&conversation, latest, CreatePr, &crate::id())
                .unwrap();
            assert_eq!(
                counts(&store, &conversation),
                (before.0 + 1, before.1 + 1, 1)
            );
            let messages = store
                .messages_by(&conversation, "user", request.seq)
                .unwrap();
            assert_eq!(messages[0].seq, receipt.message);
            assert_eq!(messages[0].text, CreatePr.request_text());
        }
    }
}

#[test]
fn completion_admission_attributes_tagged_continuation_to_the_turns_captured_card() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("core.db")).unwrap();
    let role = crate::lean::COMMENT_ORCHESTRATOR;
    for superseded in [false, true] {
        let conversation = store.create_conversation("project").unwrap().id;
        let captured = completed(&store, &conversation);
        let comment = store
            .add_message(
                &conversation,
                "user",
                "[user comment #1 on plan] Please continue",
            )
            .unwrap();
        let turn = store
            .start_turn(&conversation, role, "fixture", comment.seq, None)
            .unwrap();
        store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "turn_queued",
                &json!({"role": role}),
            )
            .unwrap();
        let latest = if superseded {
            completed(&store, &conversation)
        } else {
            captured
        };
        store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "turn_started",
                &json!({"role": role}),
            )
            .unwrap();
        store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "session_action_result",
                &json!({"action": "continue_work", "result": {"status": "succeeded", "summary": "Continued"}}),
            )
            .unwrap();

        let before = counts(&store, &conversation);
        let enqueue = store.queue_completion_action(&conversation, latest, CreatePr, &crate::id());
        if superseded {
            assert!(enqueue.is_ok(), "{enqueue:?}");
            assert_eq!(
                counts(&store, &conversation),
                (before.0 + 1, before.1 + 1, 1)
            );
        } else {
            let error = enqueue.unwrap_err();
            assert!(error.to_string().contains("already continued"), "{error}");
            assert_eq!(counts(&store, &conversation), before);
        }
    }
}

#[test]
fn completion_admission_settles_only_action_messages_owned_by_a_finished_turn() {
    use crate::lean::{COMMENT_ORCHESTRATOR, ORCHESTRATOR};

    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("core.db")).unwrap();
    for (role, comment_after_completion, recorded_membership, tagged_first, owns_request) in [
        (COMMENT_ORCHESTRATOR, true, None, false, false),
        (ORCHESTRATOR, true, None, true, false),
        (COMMENT_ORCHESTRATOR, false, None, false, true),
        (COMMENT_ORCHESTRATOR, true, Some(true), false, true),
        (COMMENT_ORCHESTRATOR, false, Some(false), false, false),
    ] {
        let conversation = store.create_conversation("project").unwrap().id;
        completed(&store, &conversation);
        let action = store
            .add_message(&conversation, "user", ContinueWork.request_text())
            .unwrap();
        let latest = comment_after_completion.then(|| completed(&store, &conversation));
        let comment = store
            .add_message(
                &conversation,
                "user",
                "[user comment #1 on plan] Please continue",
            )
            .unwrap();
        let latest = latest.unwrap_or_else(|| completed(&store, &conversation));
        let turn = store
            .start_turn(&conversation, role, "fixture", comment.seq, None)
            .unwrap();
        if tagged_first {
            store
                .add_message(
                    &conversation,
                    "user",
                    "[user comment #2 on plan] Also check this",
                )
                .unwrap();
        }
        let mut queued = json!({"role": role});
        if let Some(includes_request) = recorded_membership {
            let members: Vec<_> = includes_request.then_some(action.seq).into_iter().collect();
            queued["action_messages"] = json!(members);
        }
        store
            .append_event(&conversation, Some(&turn.id), None, "turn_queued", &queued)
            .unwrap();
        let success = json!({"action": "continue_work", "result": {"status": "succeeded", "summary": "Continued"}});
        if tagged_first {
            store
                .append_event(
                    &conversation,
                    Some(&turn.id),
                    None,
                    "session_action_result",
                    &success,
                )
                .unwrap();
        }
        store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
        store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "turn_finished",
                &json!({"role": role, "status": "done"}),
            )
            .unwrap();
        store
            .append_event(&conversation, None, None, "session_action_result", &success)
            .unwrap();

        let before = counts(&store, &conversation);
        let enqueue = store.queue_completion_action(&conversation, latest, CreatePr, &crate::id());
        if owns_request {
            let error = enqueue.unwrap_err();
            assert!(error.to_string().contains("already continued"), "{error}");
            assert_eq!(counts(&store, &conversation), before);
        } else {
            assert!(enqueue.is_ok(), "{enqueue:?}");
            assert_eq!(
                counts(&store, &conversation),
                (before.0 + 1, before.1 + 1, 1)
            );
        }
    }
}

#[test]
fn comments_and_internal_messages_leave_completion_actions_available() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let completion = completed(&store, &conversation);
    store
        .add_message(
            &conversation,
            "user",
            "[user comment #1 on plan] Clarify the result",
        )
        .unwrap();
    store
        .append_event(
            &conversation,
            None,
            None,
            "message",
            &json!({"author":"user","text":"internal","internal":true}),
        )
        .unwrap();
    store
        .queue_completion_action(&conversation, completion, ContinueWork, &crate::id())
        .unwrap();
}

#[test]
fn completion_admission_keeps_a_pending_action_through_a_switched_turn() {
    use crate::id;
    use crate::lean::ORCHESTRATOR;
    use crate::lean::native::blocks::{BlockCause, ProviderBlock};
    use crate::lean::store::provider_blocks::{SwitchOutcome, SwitchRequest};
    use serde_json::Value;

    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("core.db")).unwrap();
    for switched in [true, false] {
        let conversation = store.create_conversation("project").unwrap().id;
        completed(&store, &conversation);
        let action = store
            .add_message(&conversation, "user", ContinueWork.request_text())
            .unwrap();
        let blocked = store
            .start_turn(&conversation, ORCHESTRATOR, "claude", action.seq, None)
            .unwrap();
        let captured = json!({"role": ORCHESTRATOR, "action_messages": [action.seq]});
        let append = |turn: &str, kind: &str, payload: &Value| {
            store
                .append_event(&conversation, Some(turn), None, kind, payload)
                .unwrap();
        };
        append(&blocked.id, "turn_queued", &captured);
        let successor = if switched {
            let block = ProviderBlock {
                cause: BlockCause::Quota,
                reason: "usage limit reached".into(),
                resets_at_ms: None,
            };
            let outcome = store
                .switch_turn(SwitchRequest {
                    blocked_turn: &blocked.id,
                    role: ORCHESTRATOR,
                    from_profile: "primary",
                    from_provider: "claude",
                    to_profile: "backup",
                    to_provider: "codex",
                    block: &block,
                    learned: None,
                    launched: true,
                    prompt_bytes: Some(10),
                    upto_message: action.seq,
                    plan_id: None,
                    review_generation: None,
                })
                .unwrap();
            let SwitchOutcome::Switched(successor) = outcome else {
                panic!("expected a switch, got {outcome:?}");
            };
            successor
        } else {
            store
                .finish_turn(&blocked.id, TurnStatus::Failed, Some("failed"))
                .unwrap();
            append(
                &blocked.id,
                "turn_finished",
                &json!({"role": ORCHESTRATOR, "status": "failed"}),
            );
            store
                .start_turn(&conversation, ORCHESTRATOR, "codex", action.seq, None)
                .unwrap()
        };
        let latest = completed(&store, &conversation);
        append(&successor.id, "turn_started", &captured);
        append(
            &successor.id,
            "session_action_result",
            &json!({"action": "continue_work", "result": {"status": "succeeded", "summary": "Continued"}}),
        );
        store
            .finish_turn(&successor.id, TurnStatus::Done, None)
            .unwrap();
        append(
            &successor.id,
            "turn_finished",
            &json!({"role": ORCHESTRATOR, "status": "done"}),
        );

        let enqueue = store.queue_completion_action(&conversation, latest, CreatePr, &id());
        if switched {
            assert!(enqueue.is_ok(), "{enqueue:?}");
        } else {
            let error = enqueue.unwrap_err();
            assert!(error.to_string().contains("already continued"), "{error}");
        }
    }
}
