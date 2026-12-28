use super::*;

#[cfg(test)]
mod mail_tests {
    use super::*;

    #[test]
    fn steered_mail_belongs_to_its_turn_and_returns_to_the_queue_when_the_turn_fails() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let mail = |text: &str| {
            store
                .add_mail(
                    &conversation.id,
                    "orchestrator",
                    &Mail {
                        id: 0,
                        sender: "user".into(),
                        recipient: "orchestrator".into(),
                        kind: "agent_work".into(),
                        text: text.into(),
                        created_ms: 0,
                        delivered_turn: None,
                        delivered_ms: None,
                        state: "queued".into(),
                    },
                )
                .unwrap()
        };
        let (steered, waiting) = (mail("look at the README too"), mail("later"));
        let turn = store
            .start_turn(&conversation.id, "orchestrator", "codex", 0, None)
            .unwrap();
        assert!(
            store
                .mark_steered(&conversation.id, steered.id, &turn.id)
                .unwrap()
        );
        assert!(
            !store
                .mark_steered(&conversation.id, steered.id, &turn.id)
                .unwrap()
        );
        let pending = store
            .pending_mail(&conversation.id, "orchestrator")
            .unwrap();
        assert_eq!(
            pending.iter().map(|m| m.id).collect::<Vec<_>>(),
            [waiting.id]
        );
        let delivered = store.events_since(&conversation.id, 0, 100).unwrap();
        assert!(delivered.iter().any(|event| event.kind == "mail_delivered"
            && event.payload["state"] == "steered"
            && event.payload["recipient"] == "orchestrator"));

        assert_eq!(store.requeue_steered(&turn.id).unwrap(), [steered.id]);
        let pending = store
            .pending_mail(&conversation.id, "orchestrator")
            .unwrap();
        assert_eq!(pending.len(), 2);
    }

    #[test]
    fn queued_mail_survives_reopen_and_delivery_is_read_back() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("core.db");
        let store = Store::open(&path).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let queued = store
            .add_mail(
                &conversation.id,
                "worker:task-1",
                &Mail {
                    id: 0,
                    sender: "orchestrator".into(),
                    recipient: "worker:task-1".into(),
                    kind: "feedback".into(),
                    text: "Keep the 👩‍💻 source unchanged".into(),
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )
            .unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let pending = store
            .pending_mail(&conversation.id, "worker:task-1")
            .unwrap();
        assert_eq!(pending, std::slice::from_ref(&queued));
        let turn = store
            .start_turn(&conversation.id, "worker:task-1", "codex", 0, None)
            .unwrap();
        store
            .mark_delivered(&conversation.id, &[queued.id], &turn.id)
            .unwrap();
        assert!(
            store
                .pending_mail(&conversation.id, "worker:task-1")
                .unwrap()
                .is_empty()
        );
        let delivered = store.mail(&conversation.id).unwrap();
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].text, queued.text);
        assert_eq!(
            delivered[0].delivered_turn.as_deref(),
            Some(turn.id.as_str())
        );
        assert_eq!(delivered[0].state, "delivered");
    }

    #[test]
    fn orchestrator_mail_requires_its_recorded_user_message_source() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let other = store.create_conversation("other").unwrap();
        let mut pairs = vec![];
        for _ in 0..2 {
            let receipt = store
                .enqueue_agent_message(&AgentMessage {
                    conversation: conversation.id.clone(),
                    plan: None,
                    recipient: "orchestrator".into(),
                    operation_id: crate::id(),
                    expected_round: None,
                    expected_run: None,
                    delivery: Default::default(),
                    text: "same correction 👩‍💻".into(),
                })
                .unwrap();
            let mail = receipt["mail"].as_u64().unwrap();
            let message = store
                .messages_by(&conversation.id, "user", 0)
                .unwrap()
                .last()
                .unwrap()
                .seq;
            assert_eq!(
                store
                    .agent_mail_user_message(&conversation.id, mail)
                    .unwrap(),
                Some(message)
            );
            assert_eq!(
                store.agent_mail_user_message(&other.id, mail).unwrap(),
                None
            );
            pairs.push((mail, message));
        }
        assert_ne!(pairs[0].1, pairs[1].1);
        // Removing attribution is corruption, not permission to infer a source
        // from whichever message happens to occupy the next event position.
        store.db().execute("UPDATE events SET payload=json_remove(payload,'$.user_message') WHERE conversation_id=?1 AND kind='mail'",[&conversation.id]).unwrap();
        for (mail, _) in pairs {
            let error = store
                .agent_mail_user_message(&conversation.id, mail)
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("no recorded user message source")
            );
        }
        let schema: u32 = store
            .db()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema, crate::lean::store::SCHEMA);
    }

    #[test]
    fn session_events_page_references_and_enforce_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.db");
        let store = Store::open(&path).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let other = store.create_conversation("other").unwrap();
        let turn = store
            .start_turn(&conversation.id, "orchestrator", "codex", 0, None)
            .unwrap();
        let text = "é👩‍💻".repeat(600_000);
        let seq = store
            .append_event(
                &conversation.id,
                Some(&turn.id),
                None,
                "agent",
                &serde_json::json!({"type":"prompt","text":text}),
            )
            .unwrap();
        store
            .append_event(
                &conversation.id,
                Some(&turn.id),
                None,
                "agent_final",
                &serde_json::json!({"text":text}),
            )
            .unwrap();
        let page = store
            .session_events(&conversation.id, &turn.id, 0, 1)
            .unwrap();
        assert_eq!(page["has_more"], true);
        assert_eq!(page["events"][0]["seq"], seq);
        assert!(page.to_string().len() < 1000);
        assert!(store.session_events(&other.id, &turn.id, 0, 1).is_err());
        assert!(store.session_content(&other.id, seq, "text", 0).is_err());
        let mut restored = String::new();
        let mut offset = 0;
        loop {
            let chunk = store
                .session_content(&conversation.id, seq, "text", offset)
                .unwrap();
            restored.push_str(&chunk.text);
            if chunk.done {
                break;
            }
            offset = chunk.next_offset;
        }
        assert_eq!(restored, text);
        drop(store);
        let reopened = Store::open(&path).unwrap();
        let events = reopened.events_since(&conversation.id, seq - 1, 2).unwrap();
        assert_eq!(events[0].payload["text"], text);
        assert_eq!(events[1].payload["text"], text);
    }
}

#[cfg(test)]
mod round_tests {
    use super::*;

    #[test]
    fn rounds_keep_results_turn_scope_and_idempotent_messages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.db");
        let store = Store::open(&path).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let mut task = store
            .add_plan(
                &conversation.id,
                &[serde_json::json!({"id":"t1","title":"task"})],
            )
            .unwrap()
            .remove(0);
        task.round = 1;
        task.status = "working".into();
        task.report = Some("report one".into());
        store.update_task(&task).unwrap();
        let role = format!("worker:{}", task.id);
        let turn = store
            .start_turn(&conversation.id, &role, "codex", 0, Some(&task.plan_id))
            .unwrap();
        task.status = "approved".into();
        task.base = Some("base-one".into());
        task.result = Some("result-one".into());
        store.update_task(&task).unwrap();
        let request = AgentMessage {
            conversation: conversation.id.clone(),
            plan: Some(task.plan_id.clone()),
            recipient: role,
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_round: Some(1),
            expected_run: None,
            delivery: Default::default(),
            text: "fix 👩‍💻".into(),
        };
        let receipt = store.enqueue_agent_message(&request).unwrap();
        assert_eq!(
            store.enqueue_agent_message(&request).unwrap()["mail"],
            receipt["mail"]
        );
        assert_eq!(
            store
                .pending_mail(&conversation.id, &request.recipient)
                .unwrap()
                .len(),
            1
        );
        let queued = store.task_by_id(&task.id).unwrap().unwrap();
        assert_eq!(queued.status, "queued");
        assert!(queued.result.is_none());
        let old = store.task_round(&task.id, 1).unwrap();
        assert_eq!(old["status"], "approved");
        assert_eq!(old["result"], "result-one");
        assert_eq!(old["turns"][0]["turn_id"], turn.id);
        let mut conflicting = request.clone();
        conflicting.text = "different".into();
        assert!(store.enqueue_agent_message(&conflicting).is_err());
        conflicting.operation_id = uuid::Uuid::new_v4().to_string();
        conflicting.expected_round = Some(0);
        assert!(store.enqueue_agent_message(&conflicting).is_err());
        task.round = 2;
        task.report = Some("report two".into());
        store.update_task(&task).unwrap();
        assert_eq!(store.task_rounds(&task.id).unwrap().len(), 2);
        assert_eq!(
            store.task_round(&task.id, 1).unwrap()["report"],
            "report one"
        );
        let new_turn = store
            .start_turn(
                &conversation.id,
                &request.recipient,
                "codex",
                0,
                Some(&task.plan_id),
            )
            .unwrap();
        store
            .mark_delivered(
                &conversation.id,
                &[receipt["mail"].as_u64().unwrap()],
                &new_turn.id,
            )
            .unwrap();
        assert!(
            store.task_round(&task.id, 1).unwrap()["messages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store.task_round(&task.id, 2).unwrap()["messages"][0]["id"],
            receipt["mail"]
        );
        let page = store
            .history_messages(
                &conversation.id,
                &HistoryScope::Round {
                    task: task.id.clone(),
                    round: 2,
                },
                0,
                1,
            )
            .unwrap();
        assert_eq!(page["messages"][0]["id"], receipt["mail"]);
        assert!(page["messages"][0]["content"]["session_content"].is_object());
        let mail_id = receipt["mail"].as_u64().unwrap();
        let stored: String = store
            .db()
            .query_row(
                "SELECT text FROM mail WHERE id=?1",
                params![mail_id as i64],
                |row| row.get(0),
            )
            .unwrap();
        store
            .db()
            .execute(
                "UPDATE mail SET text=?1 WHERE id=?2",
                params!["obsolete inline text", mail_id as i64],
            )
            .unwrap();
        assert!(
            store
                .history_content(&conversation.id, &ContentOwner::Mail { id: mail_id }, 0)
                .is_err()
        );
        assert!(
            store
                .history_messages(
                    &conversation.id,
                    &HistoryScope::Round {
                        task: task.id.clone(),
                        round: 2,
                    },
                    0,
                    1
                )
                .is_err()
        );
        store
            .db()
            .execute(
                "UPDATE mail SET text=?1 WHERE id=?2",
                params![stored, mail_id as i64],
            )
            .unwrap();
        let foreign = store.create_conversation("foreign").unwrap();
        assert!(
            store
                .history_content(
                    &foreign.id,
                    &ContentOwner::Mail {
                        id: receipt["mail"].as_u64().unwrap()
                    },
                    0
                )
                .is_err()
        );
        assert!(
            store
                .history_messages(
                    &foreign.id,
                    &HistoryScope::Round {
                        task: task.id.clone(),
                        round: 2
                    },
                    0,
                    1
                )
                .is_err()
        );
        let refs = store.task_round_with_references(&task.id, 2, true).unwrap();
        assert!(refs["report"]["session_content"].is_object());
        assert_eq!(
            store
                .history_content(
                    &conversation.id,
                    &ContentOwner::Round {
                        task: task.id.clone(),
                        round: 2,
                        field: "report".into()
                    },
                    0
                )
                .unwrap()
                .text,
            "report two"
        );
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.task_round(&task.id, 2).unwrap()["report"],
            "report two"
        );
        assert_eq!(
            store.enqueue_agent_message(&request).unwrap()["mail"],
            receipt["mail"]
        );
    }

    #[test]
    fn historical_checks_use_retained_catalog() {
        use crate::lean::store::ReviewRiskSelection;
        let sel = |id: &str, text: &str| ReviewRiskSelection::new(id, text);
        let spec = |id: &str, goal: &str, criteria: &str| {
            serde_json::json!({
                "id": id, "title": id,
                "acceptance_criteria": [{"id": "C1", "text": criteria}],
                "goal": goal, "change_kind": "none", "kind": "analysis"
            })
        };
        let verdict = |ids: &[&str]| {
            let mut coverage = serde_json::Map::new();
            for id in ids {
                coverage.insert(
                    (*id).into(),
                    serde_json::json!({"status": "ok", "note": format!("checked {id}")}),
                );
            }
            serde_json::json!({"approved": true, "round": 1, "result": "result", "coverage": coverage, "findings": []})
        };
        let obligation_ids = |value: &Value| -> Vec<String> {
            value["obligations"]
                .as_array()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry["id"].as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.db");
        let store = Store::open(&path).unwrap();
        let conversation = store.create_conversation("project").unwrap();

        // Review A: pinned custom/edited risks for generation 0.
        let mut task = store
            .add_plan(&conversation.id, &[spec("a-task", "A goal", "A criteria")])
            .unwrap()
            .remove(0);
        let a_risks = vec![
            sel("R900", "Original A risk. How to check: inspect A"),
            sel("R901", "Second A risk. How to check: read A"),
        ];
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &a_risks)
            .unwrap();
        task.round = 1;
        task.status = "approved".into();
        task.report = Some("A report".into());
        task.base = Some("base-a".into());
        task.result = Some("result-a".into());
        task.verdict = Some(verdict(&["goal", "C1", "R900", "R901"]));
        store.update_task(&task).unwrap();
        store
            .set_check(&task.id, 1, "R900", "settled", Some("ok"), "A evidence")
            .unwrap();
        store
            .set_check(
                &task.id,
                1,
                "C1",
                "settled",
                Some("ok"),
                "A criteria evidence",
            )
            .unwrap();

        // Generation 1 with Config B risks and a new saved spec.
        store
            .db()
            .execute(
                "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
                [&task.id],
            )
            .unwrap();
        store
            .get_or_pin_review_risks(
                &task.id,
                1,
                1,
                &[sel("R999", "Config B risk. How to check: inspect B")],
            )
            .unwrap();
        task.input_generation = 1;
        task.spec = spec("a-task", "B goal", "B criteria");
        task.round = 2;
        task.report = Some("B report".into());
        task.verdict = Some(verdict(&["goal", "C1", "R999"]));
        store.update_task(&task).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();

        // Old round keeps A ids, exact text, saved goal/criteria, notes and counts.
        let old = store.task_round(&task.id, 1).unwrap();
        assert_eq!(old["spec"]["goal"], "A goal");
        assert_eq!(old["spec"]["acceptance_criteria"][0]["text"], "A criteria");
        assert_eq!(obligation_ids(&old), ["goal", "C1", "R900", "R901", "H011"]);
        assert_eq!(
            old["obligations"][2]["text"],
            "Original A risk. How to check: inspect A"
        );
        assert_eq!(
            old["obligations"][3]["text"],
            "Second A risk. How to check: read A"
        );
        assert_eq!(old["checks"].as_array().unwrap().len(), 2);
        assert_eq!(old["verdict"]["coverage"]["R900"]["note"], "checked R900");
        // Current round uses the generation-1 pin.
        let current = store.task_round(&task.id, 2).unwrap();
        assert_eq!(current["spec"]["goal"], "B goal");
        assert_eq!(obligation_ids(&current), ["goal", "C1", "R999", "H011"]);
        assert_eq!(
            current["obligations"][2]["text"],
            "Config B risk. How to check: inspect B"
        );

        // Explicit empty pin remains only goal and criteria.
        let mut empty = store
            .add_plan(
                &conversation.id,
                &[spec("empty-task", "Empty goal", "Empty criteria")],
            )
            .unwrap()
            .remove(0);
        store.get_or_pin_review_risks(&empty.id, 0, 0, &[]).unwrap();
        empty.round = 1;
        empty.status = "approved".into();
        empty.verdict = Some(verdict(&["goal", "C1"]));
        store.update_task(&empty).unwrap();
        assert_eq!(
            obligation_ids(&store.task_round(&empty.id, 1).unwrap()),
            ["goal", "C1", "H011"]
        );
        // Older snapshots can lack the generation field and have no reviewer
        // turns for this round. The current-round fallback must release the
        // database lock before looking up the current task.
        let mut old_snapshot = store.task_round(&empty.id, 1).unwrap();
        old_snapshot
            .as_object_mut()
            .unwrap()
            .remove("input_generation");
        let content = store.content.write(&old_snapshot.to_string()).unwrap();
        store
            .db()
            .execute(
                "UPDATE task_rounds SET content=?1 WHERE task_id=?2 AND round=1",
                params![serde_json::to_string(&content).unwrap(), empty.id],
            )
            .unwrap();
        assert_eq!(
            obligation_ids(&store.task_round(&empty.id, 1).unwrap()),
            ["goal", "C1", "H011"]
        );

        // Genuine legacy review: shipped defaults for the saved spec.
        let mut legacy = store
            .add_plan(
                &conversation.id,
                &[spec("legacy-task", "Legacy goal", "Legacy criteria")],
            )
            .unwrap()
            .remove(0);
        let legacy_turn = store
            .start_turn(
                &conversation.id,
                &format!("reviewer:{}", legacy.id),
                "fixture",
                0,
                Some(&legacy.plan_id),
            )
            .unwrap();
        store
            .finish_turn(&legacy_turn.id, TurnStatus::Done, None)
            .unwrap();
        legacy.round = 1;
        legacy.status = "approved".into();
        legacy.verdict = Some(verdict(&["goal", "C1"]));
        store.update_task(&legacy).unwrap();
        let legacy_round = store.task_round(&legacy.id, 1).unwrap();
        let contract: crate::lean::tasks::TaskContract =
            serde_json::from_value(legacy_round["spec"].clone()).unwrap();
        assert_eq!(
            obligation_ids(&legacy_round),
            crate::lean::tasks::review_obligations(
                &contract,
                &crate::lean::risks::default_for_task(&contract)
            )
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
        );
        assert!(!obligation_ids(&legacy_round).contains(&"R900".to_owned()));

        // Unavailable history stays unavailable, with no projection.
        let unavailable = store
            .add_plan(
                &conversation.id,
                &[spec("unavailable-task", "U goal", "U criteria")],
            )
            .unwrap()
            .remove(0);
        store
            .db()
            .execute("UPDATE tasks SET round=5 WHERE id=?1", [&unavailable.id])
            .unwrap();
        let _turn = store
            .start_turn(
                &conversation.id,
                &format!("worker:{}", unavailable.id),
                "fixture",
                0,
                Some(&unavailable.plan_id),
            )
            .unwrap();
        store
            .db()
            .execute("UPDATE tasks SET round=1 WHERE id=?1", [&unavailable.id])
            .unwrap();
        let unavailable_round = store.task_round(&unavailable.id, 5).unwrap();
        assert_eq!(unavailable_round["history_unavailable"], true);
        assert!(unavailable_round.get("obligations").is_none());

        // Deleting a marked generation's pin payload surfaces failure,
        // never default or Config B text.
        let mut marked = store
            .add_plan(
                &conversation.id,
                &[spec("marked-task", "Marked goal", "Marked criteria")],
            )
            .unwrap()
            .remove(0);
        store
            .get_or_pin_review_risks(
                &marked.id,
                0,
                0,
                &[sel("R900", "Marked A risk. How to check: inspect")],
            )
            .unwrap();
        let _marked_turn = store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation.id,
                task: &marked.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&marked.plan_id),
                expected_generation: 0,
            })
            .unwrap();
        marked.round = 1;
        marked.status = "approved".into();
        marked.verdict = Some(verdict(&["goal", "C1", "R900"]));
        store.update_task(&marked).unwrap();
        assert_eq!(
            obligation_ids(&store.task_round(&marked.id, 1).unwrap()),
            ["goal", "C1", "R900", "H011"]
        );
        store
            .db()
            .execute(
                "DELETE FROM task_review_risks WHERE task_id=?1 AND generation=0",
                [&marked.id],
            )
            .unwrap();
        assert!(store.task_round(&marked.id, 1).is_err());
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn failed_round_attribution_rolls_back_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let task = store
            .add_plan(
                &conversation.id,
                &[serde_json::json!({"id":"t1","title":"task"})],
            )
            .unwrap()
            .remove(0);
        store.db().execute_batch("CREATE TRIGGER reject_scope BEFORE INSERT ON turn_scopes BEGIN SELECT RAISE(ABORT,'scope failure'); END;").unwrap();
        assert!(
            store
                .start_turn(
                    &conversation.id,
                    &format!("worker:{}", task.id),
                    "codex",
                    0,
                    Some(&task.plan_id)
                )
                .is_err()
        );
        let count: i64 = store
            .db()
            .query_row("SELECT count(*) FROM turns", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn restart_does_not_infer_missing_round_attribution() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.db");
        let store = Store::open(&path).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let mut task = store
            .add_plan(
                &conversation.id,
                &[serde_json::json!({"id":"t1","title":"task"})],
            )
            .unwrap()
            .remove(0);
        task.round = 7;
        task.status = "working".into();
        store.update_task(&task).unwrap();
        store
            .append_event(
                &conversation.id,
                None,
                Some(&task.plan_id),
                "task",
                &serde_json::json!({"task":task.id,"round":7,"status":"working"}),
            )
            .unwrap();
        let role = format!("worker:{}", task.id);
        let known = store
            .start_turn(&conversation.id, &role, "codex", 0, Some(&task.plan_id))
            .unwrap();
        store
            .append_event(
                &conversation.id,
                Some(&known.id),
                Some(&task.plan_id),
                "turn_started",
                &serde_json::json!({"role":role}),
            )
            .unwrap();
        store
            .append_event(
                &conversation.id,
                None,
                Some(&task.plan_id),
                "task",
                &serde_json::json!({"task":task.id,"round":7,"status":"approved"}),
            )
            .unwrap();
        let unknown = store
            .start_turn(&conversation.id, &role, "codex", 0, Some(&task.plan_id))
            .unwrap();
        store
            .append_event(
                &conversation.id,
                Some(&unknown.id),
                Some(&task.plan_id),
                "turn_started",
                &serde_json::json!({"role":role}),
            )
            .unwrap();
        task.round = 8;
        store.update_task(&task).unwrap();
        store
            .db()
            .execute_batch("DELETE FROM turn_scopes; DELETE FROM task_rounds WHERE round=7;")
            .unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(store.task_round(&task.id, 7).is_err());
        let assigned: bool = store
            .db()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM turn_scopes WHERE turn_id=?1)",
                [unknown.id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!assigned);
    }
}
