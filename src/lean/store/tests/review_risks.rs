use super::*;
use crate::lean::store::{ReviewRiskBinding, ReviewRiskSelection};
use serde_json::json;

fn sel(id: &str, text: &str) -> ReviewRiskSelection {
    ReviewRiskSelection::new(id, text)
}

fn make_task(store: &Store, conversation: &str, name: &str) -> Task {
    store
        .add_plan(
            conversation,
            &[json!({"id": name, "title": name, "acceptance_criteria": [{"id": "C1", "text": "verified"}], "goal": format!("Inspect {name}"), "change_kind": "none", "kind": "analysis", "reviewer": {"summary": "Check"}})],
        )
        .unwrap()
        .remove(0)
}

fn default_selection(task: &Task) -> Vec<ReviewRiskSelection> {
    let contract: crate::lean::tasks::TaskContract =
        serde_json::from_value(task.spec.clone()).unwrap();
    crate::lean::risks::default_for_task(&contract)
        .into_iter()
        .map(|(id, text)| ReviewRiskSelection { id, text })
        .collect()
}

fn generation_of(store: &Store, task: &str) -> i64 {
    store
        .db()
        .query_row(
            "SELECT coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0)",
            [task],
            |row| row.get(0),
        )
        .unwrap()
}

fn index_exists(store: &Store, name: &str) -> bool {
    store
        .db()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1)",
            [name],
            |row| row.get(0),
        )
        .unwrap()
}

fn marked_by_turn_plan_uses_index(store: &Store, task: &str, generation: i64) {
    // The exact predicate used by marked_by_turn_tx in review_risks.rs.
    let db = store.db();
    let mut stmt = db
        .prepare("EXPLAIN QUERY PLAN SELECT EXISTS(SELECT 1 FROM turn_review_risk_bindings WHERE task_id=?1 AND generation=?2)")
        .unwrap();
    let details = stmt
        .query_map(params![task, generation], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("; ");
    assert!(
        details.contains("idx_turn_review_risk_bindings_task_generation"),
        "marked_by_turn predicate must use the task_id,generation index, plan: {details}"
    );
}

#[test]
fn turn_review_risk_bindings_index_is_created_on_fresh_install() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    assert!(index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
    let sql: String = store
        .db()
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='index' AND name='idx_turn_review_risk_bindings_task_generation'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        sql.contains("turn_review_risk_bindings(task_id, generation)")
            || sql.contains("turn_review_risk_bindings(task_id,generation)"),
        "index must be on (task_id, generation) in that order: {sql}"
    );
    // Idempotent: reopening a fresh database must not fail on the index.
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
}

#[test]
fn turn_review_risk_bindings_index_migrates_pre_index_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let task = make_task(&store, &conversation, "indexed-task");
    let first = vec![sel("R1", "first text"), sel("R2", "second text")];
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &first)
            .unwrap(),
        first
    );
    let turn = store
        .start_review_turn_marked(ReviewTurnRequest {
            conversation: &conversation,
            task: &task.id,
            provider: "fixture",
            upto_message: 0,
            plan_id: Some(&task.plan_id),
            expected_generation: 0,
        })
        .unwrap();
    // Snapshot rows that must survive the index-only migration unchanged.
    let snapshot = |store: &Store| -> Vec<(String, String, i64, String)> {
        store
            .db()
            .prepare("SELECT turn_id, task_id, generation, format FROM turn_review_risk_bindings ORDER BY turn_id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let before = snapshot(&store);
    assert_eq!(before.len(), 1);
    assert!(index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
    // Model the prior schema: remove only the new index, keep all rows.
    store
        .db()
        .execute(
            "DROP INDEX idx_turn_review_risk_bindings_task_generation",
            [],
        )
        .unwrap();
    assert!(!index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
    assert_eq!(snapshot(&store), before);
    drop(store);
    // Reopening through Store::open recreates the index additively.
    let store = Store::open(&path).unwrap();
    assert!(index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
    assert_eq!(snapshot(&store), before);
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(first.clone())
    );
    assert_eq!(
        store.review_risk_binding_for_turn(&turn.id).unwrap(),
        ReviewRiskBinding::Pinned(first.clone())
    );
    // A different subsequent candidate still returns the first selection.
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &[sel("R9", "changed text")])
            .unwrap(),
        first
    );
    marked_by_turn_plan_uses_index(&store, &task.id, 0);
    // A second reopen is also idempotent.
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(index_exists(
        &store,
        "idx_turn_review_risk_bindings_task_generation"
    ));
    assert_eq!(snapshot(&store), before);
    marked_by_turn_plan_uses_index(&store, &task.id, 0);
}

fn marker_count(store: &Store, task: &str, generation: i64) -> i64 {
    store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_risk_bindings WHERE task_id=?1 AND generation=?2",
            params![task, generation],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_valid_catalog_over_1024_entries_retains_exact_ordered_selection() {
    pin_large_catalog(1025);
}

fn pin_large_catalog(count: usize) -> (crate::lean::tasks::TaskContract, Vec<ReviewRiskSelection>) {
    let entries: String = (0..count)
        .map(|index| {
            format!(
                "[[review_risks.analysis]]\nid = \"R{}\"\nproblem = \"Problem {index}\"\ndetect = \"Check {index}\"\n",
                10000 - index
            )
        })
        .collect();
    let config = crate::config::Config::from_toml(&format!(
        "{}\n{entries}",
        include_str!("../../../../examples/antislop.toml")
    ))
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let task = make_task(&store, &conversation.id, "large-catalog");
    let contract = serde_json::from_value(task.spec.clone()).unwrap();
    let expected: Vec<_> = crate::lean::risks::effective_for_task(&config, &contract)
        .into_iter()
        .map(|(id, text)| ReviewRiskSelection::new(id, text))
        .collect();
    assert_eq!(expected.len(), count);
    assert_eq!(expected[0].id, "R10000");
    assert_eq!(expected[count - 1].id, format!("R{}", 10001 - count));
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &expected)
            .unwrap(),
        expected
    );
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(expected.clone())
    );
    assert_eq!(
        store.get_or_pin_review_risks(&task.id, 0, 0, &[]).unwrap(),
        expected
    );
    (contract, expected)
}

#[test]
fn large_pinned_catalog_review_has_room_for_mandatory_coverage() {
    use crate::lean::turn_result::{TurnResult, task_tool_result};

    let (contract, retained) = pin_large_catalog(8000);
    let selected: Vec<_> = retained
        .into_iter()
        .map(|risk| (risk.id, risk.text))
        .collect();
    assert_large_catalog_verdict_rules(&contract, &selected);
    assert_large_catalog_settlement(&contract, &selected);
    assert_goal_and_criteria_without_risks(&contract);
    let checks: serde_json::Map<String, Value> =
        crate::lean::tasks::review_obligations(&contract, &selected)
            .into_iter()
            .map(|(id, _)| (id, json!({"status": "ok", "note": "x"})))
            .collect();
    let mut result = task_tool_result(
        "review",
        &json!({"report": "x", "checks": checks, "findings": []}),
    )
    .unwrap();
    const LIMIT: usize = 256 * 1024;
    assert!(serde_json::to_vec(&result).unwrap().len() > LIMIT);
    result
        .validate_task_with_selection(&contract, true, &selected)
        .unwrap();

    let mut without_coverage = result.clone();
    if let TurnResult::Review { verdict, .. } = &mut without_coverage {
        verdict.coverage.clear();
    }
    let discretionary_bytes = serde_json::to_vec(&without_coverage).unwrap().len();
    let TurnResult::Review { report, .. } = &mut result else {
        panic!("expected review");
    };
    report.push_str(&"x".repeat(LIMIT - discretionary_bytes));
    result
        .validate_task_with_selection(&contract, true, &selected)
        .unwrap();

    // At the budget boundary, even one extra note byte exceeds the allowance.
    let mut oversized = result.clone();
    if let TurnResult::Review { verdict, .. } = &mut oversized {
        verdict.coverage["goal"]["note"] = json!("xx");
    }
    assert!(
        oversized
            .validate_task_with_selection(&contract, true, &selected)
            .unwrap_err()
            .to_string()
            .contains("exceeds 256 KiB")
    );
    let mut oversized = result.clone();
    if let TurnResult::Review { report, .. } = &mut oversized {
        report.push('x');
    }
    assert!(
        oversized
            .validate_task_with_selection(&contract, true, &selected)
            .unwrap_err()
            .to_string()
            .contains("exceeds 256 KiB")
    );

    // Unknown submitted IDs cannot buy a larger budget.
    if let TurnResult::Review { verdict, .. } = &mut result {
        verdict
            .coverage
            .insert("R99999".into(), json!({"status": "ok", "note": "x"}));
    }
    assert!(
        result
            .validate_task_with_selection(&contract, true, &selected)
            .is_err()
    );
    if let TurnResult::Review { report, .. } = &mut result {
        *report = "x".into();
    }
    assert!(
        result
            .validate_task_with_selection(&contract, true, &selected)
            .unwrap_err()
            .to_string()
            .contains("use only the check ids")
    );
}

#[test]
fn task_review_risk_pin_is_immutable_and_generation_scoped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let task = make_task(&store, &conversation, "risk-task");
    let other = make_task(&store, &conversation, "empty-task");

    // Genuinely unreviewed before any pin.
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Unreviewed
    );

    let first = vec![sel("R1", "first text"), sel("R2", "second text")];
    let returned = store
        .get_or_pin_review_risks(&task.id, 0, 0, &first)
        .unwrap();
    assert_eq!(returned, first);
    // Marker and pin are created atomically.
    assert_eq!(marker_count(&store, &task.id, 0), 1);
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(first.clone())
    );

    // Differing candidate returns the original, first insert wins.
    let different = vec![sel("R9", "changed text")];
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &different)
            .unwrap(),
        first
    );
    // Expected-generation mismatch fails and writes nothing new.
    assert!(
        store
            .get_or_pin_review_risks(&task.id, 0, 1, &different)
            .is_err()
    );
    assert!(
        store
            .get_or_pin_review_risks(&task.id, 1, 1, &different)
            .is_err()
    );

    // Explicitly empty pinned list survives as a pin, distinct from unreviewed.
    assert_eq!(
        store.get_or_pin_review_risks(&other.id, 0, 0, &[]).unwrap(),
        Vec::<ReviewRiskSelection>::new()
    );
    assert_eq!(
        store.review_risk_binding(&other.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(vec![])
    );

    // A new generation accepts a changed list; the old generation stays readable.
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
            [&task.id],
        )
        .unwrap();
    let next = vec![sel("R3", "new generation text")];
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 1, 1, &next)
            .unwrap(),
        next.clone()
    );
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(first.clone())
    );
    drop(store);

    // Reopening preserves both generations and the empty pin.
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(first)
    );
    assert_eq!(
        store.review_risk_binding(&task.id, 1).unwrap(),
        ReviewRiskBinding::Pinned(next.clone())
    );
    assert_eq!(
        store.review_risk_binding(&other.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(vec![])
    );

    // Exact marked turn registration is guarded by expected generation.
    assert!(
        store
            .start_review_turn(
                ReviewTurnRequest {
                    conversation: &conversation,
                    task: &task.id,
                    provider: "fixture",
                    upto_message: 0,
                    plan_id: Some(&task.plan_id),
                    expected_generation: 0
                },
                &next
            )
            .is_err()
    );
    let turn = store
        .start_review_turn(
            ReviewTurnRequest {
                conversation: &conversation,
                task: &task.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&task.plan_id),
                expected_generation: 1,
            },
            &different,
        )
        .unwrap();
    // The already-pinned generation wins over the supplied candidate.
    assert_eq!(
        store.review_risk_binding_for_turn(&turn.id).unwrap(),
        ReviewRiskBinding::Pinned(next.clone())
    );
    let bound: i64 = store
        .db()
        .query_row(
            "SELECT count(*) FROM turn_review_risk_bindings WHERE turn_id=?1 AND task_id=?2 AND generation=1",
            params![turn.id, task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(bound, 1);

    // Malformed retained data is an error, never a fallback.
    store
        .db()
        .execute(
            "UPDATE task_review_risks SET risks='[{\"id\":\"R1\"}]' WHERE task_id=?1 AND generation=1",
            [&task.id],
        )
        .unwrap();
    assert!(store.review_risk_binding(&task.id, 1).is_err());
    assert!(store.review_risk_binding_for_turn(&turn.id).is_err());
    assert!(
        store
            .get_or_pin_review_risks(&task.id, 1, 1, &next)
            .is_err()
    );
    // Restore a valid pin so the reopen check below sees a clean store.
    store
        .db()
        .execute(
            "UPDATE task_review_risks SET risks=?2 WHERE task_id=?1 AND generation=1",
            params![
                task.id,
                serde_json::json!([{"id": "R3", "text": "new generation text"}]).to_string()
            ],
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding(&task.id, 1).unwrap(),
        ReviewRiskBinding::Pinned(next)
    );
}

#[test]
fn new_review_risk_candidates_are_validated_before_pinning() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let task = make_task(&store, &conversation, "candidate-limits");

    let invalid = vec![
        sel("goal", "text"),
        sel("C1", "text"),
        sel("r1", "text"),
        sel("R", "text"),
        sel("R1", " "),
        sel("R1", "bad\ntext"),
        ReviewRiskSelection::new(format!("R{}", "1".repeat(16)), "text"),
        sel("R1", &"x".repeat(528)),
    ];
    for candidate in invalid {
        let error = store
            .get_or_pin_review_risks(&task.id, 0, 0, &[candidate])
            .unwrap_err()
            .to_string();
        assert!(error.contains("review risk selection"), "{error}");
        assert_eq!(marker_count(&store, &task.id, 0), 0, "{error}");
    }
    let duplicate = vec![sel("R1", "one"), sel("R1", "two")];
    assert!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &duplicate)
            .unwrap_err()
            .to_string()
            .contains("repeats id"),
    );
    assert_eq!(marker_count(&store, &task.id, 0), 0);

    let aggregate = (0..2200)
        .map(|index| ReviewRiskSelection::new(format!("R{:015}", 900000 + index), "x".repeat(527)))
        .collect::<Vec<_>>();
    let error = store
        .get_or_pin_review_risks(&task.id, 0, 0, &aggregate)
        .unwrap_err()
        .to_string();
    assert!(error.contains("1 MiB"), "{error}");
    assert_eq!(marker_count(&store, &task.id, 0), 0);

    let first = vec![sel("R1", "first")];
    store
        .get_or_pin_review_risks(&task.id, 0, 0, &first)
        .unwrap();
    let error = store
        .get_or_pin_review_risks(&task.id, 0, 0, &[sel("goal", "invalid")])
        .unwrap_err()
        .to_string();
    assert!(error.contains("reserved"), "{error}");
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(first)
    );
}

#[test]
fn historical_oversized_pins_are_read_and_carried_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let source = make_task(&store, &conversation, "historical-source");
    let destination = make_task(&store, &conversation, "historical-destination");
    let mut historical = vec![ReviewRiskSelection::new(
        format!("R{}", "9".repeat(20)),
        "h".repeat(600),
    )];
    historical.extend(
        (0..2200).map(|index| ReviewRiskSelection::new(format!("R{:015}", index), "h".repeat(527))),
    );
    let raw = format!("  {}  ", serde_json::to_string(&historical).unwrap());
    store
        .db()
        .execute(
            "INSERT INTO task_review_risk_bindings(task_id,generation,format) VALUES(?1,0,'v1')",
            [&source.id],
        )
        .unwrap();
    store
        .db()
        .execute(
            "INSERT INTO task_review_risks(task_id,generation,risks) VALUES(?1,0,?2)",
            params![source.id, raw.clone()],
        )
        .unwrap();
    assert_eq!(
        store.review_risk_binding(&source.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(historical.clone())
    );
    let contract: crate::lean::tasks::TaskContract =
        serde_json::from_value(source.spec.clone()).unwrap();
    let projection = store
        .obligation_projection(&source.id, 0, &contract)
        .unwrap();
    let projection = projection.as_array().unwrap();
    // The goal, the criterion and the check of its texts.
    assert_eq!(projection.len(), historical.len() + 3);
    assert_eq!(projection[2]["id"], historical[0].id);
    assert_eq!(projection[2]["text"], historical[0].text);
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding(&source.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(historical.clone())
    );
    {
        let mut db = store.db();
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        assert_eq!(
            super::super::review_risks::carry_review_risk_tx(
                &tx,
                &destination.id,
                &source.id,
                true,
                None,
            )
            .unwrap(),
            Some(0)
        );
        tx.commit().unwrap();
    }
    assert_eq!(
        store.review_risk_binding(&destination.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(historical.clone())
    );
    let carried_raw: String = store
        .db()
        .query_row(
            "SELECT risks FROM task_review_risks WHERE task_id=?1 AND generation=0",
            [&destination.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(carried_raw, raw);

    for malformed in [
        json!([{"id":"goal", "text":"x"}]).to_string(),
        json!([{"id":"C1", "text":"x"}]).to_string(),
        json!([{"id":"r1", "text":"x"}]).to_string(),
        json!([{"id":"R1", "text":" "}]).to_string(),
        json!([{"id":"R1", "text":"bad\ntext"}]).to_string(),
        json!([{"id":"R1", "text":"x"}, {"id":"R1", "text":"y"}]).to_string(),
        "[{\"id\":\"R1\",\"id\":\"R2\",\"text\":\"x\"}]".into(),
    ] {
        store
            .db()
            .execute(
                "UPDATE task_review_risks SET risks=?2 WHERE task_id=?1 AND generation=0",
                params![source.id, malformed],
            )
            .unwrap();
        assert!(
            store.review_risk_binding(&source.id, 0).is_err(),
            "malformed historical data must not fall back: {malformed}"
        );
    }
}

#[test]
fn legacy_and_required_review_risk_bindings_are_distinct_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let store = Store::open(&path).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let task = make_task(&store, &conversation, "legacy-task");
    let spec_before = task.spec.clone();

    // Genuine pre-activation review: legacy start_turn, no binding tables used.
    let legacy_turn = store
        .start_turn(
            &conversation,
            &format!("reviewer:{}", task.id),
            "fixture",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    store
        .finish_turn(&legacy_turn.id, TurnStatus::Done, None)
        .unwrap();

    // Simulate a prechange database: no binding tables at all.
    store
        .db()
        .execute_batch("DROP TABLE turn_review_risk_bindings; DROP TABLE task_review_risks; DROP TABLE task_review_risk_bindings;")
        .unwrap();
    drop(store);

    // Reopening installs the tables additively and keeps historical rows.
    let store = Store::open(&path).unwrap();
    let reopened_task = store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(reopened_task.spec, spec_before);
    assert_eq!(generation_of(&store, &task.id), 0);

    // Legacy reviewed generation: default selection, despite a different
    // candidate, and first upgraded pinning uses the defaults too.
    let expected_defaults = default_selection(&task);
    assert!(!expected_defaults.is_empty());
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Legacy(expected_defaults.clone())
    );
    assert_eq!(
        store.review_risk_binding_for_turn(&legacy_turn.id).unwrap(),
        ReviewRiskBinding::Legacy(expected_defaults.clone())
    );
    let different = vec![sel("R999", "not the legacy default")];
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 0, 0, &different)
            .unwrap(),
        expected_defaults
    );
    // Now pinned, still the defaults.
    assert_eq!(
        store.review_risk_binding(&task.id, 0).unwrap(),
        ReviewRiskBinding::Pinned(expected_defaults.clone())
    );

    // A new, genuinely unreviewed generation can adopt supplied candidates.
    let custom = vec![sel("R900", "custom candidate text")];
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
            [&task.id],
        )
        .unwrap();
    assert_eq!(
        store.review_risk_binding(&task.id, 1).unwrap(),
        ReviewRiskBinding::Unreviewed
    );
    assert_eq!(
        store
            .get_or_pin_review_risks(&task.id, 1, 1, &custom)
            .unwrap(),
        custom.clone()
    );
    let marked = store
        .start_review_turn_marked(ReviewTurnRequest {
            conversation: &conversation,
            task: &task.id,
            provider: "fixture",
            upto_message: 0,
            plan_id: Some(&task.plan_id),
            expected_generation: 1,
        })
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding(&task.id, 1).unwrap(),
        ReviewRiskBinding::Pinned(custom.clone())
    );
    assert_eq!(
        store.review_risk_binding_for_turn(&marked.id).unwrap(),
        ReviewRiskBinding::Pinned(custom.clone())
    );
    // The old unmarked turn remains readable as legacy history for its
    // generation, whose pin is now the derived defaults.
    assert_eq!(
        store.review_risk_binding_for_turn(&legacy_turn.id).unwrap(),
        ReviewRiskBinding::Pinned(expected_defaults)
    );

    // Simulate a missing pin: delete only the payload, marker survives.
    store
        .db()
        .execute(
            "DELETE FROM task_review_risks WHERE task_id=?1 AND generation=1",
            [&task.id],
        )
        .unwrap();
    assert_eq!(marker_count(&store, &task.id, 1), 1);
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.review_risk_binding(&task.id, 1).is_err());
    assert!(store.review_risk_binding_for_turn(&marked.id).is_err());
    assert!(
        store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation,
                task: &task.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&task.plan_id),
                expected_generation: 1
            })
            .is_err()
    );
    assert!(
        store
            .start_review_turn(
                ReviewTurnRequest {
                    conversation: &conversation,
                    task: &task.id,
                    provider: "fixture",
                    upto_message: 0,
                    plan_id: Some(&task.plan_id),
                    expected_generation: 1
                },
                &custom
            )
            .is_err()
    );
    assert!(
        store
            .get_or_pin_review_risks(&task.id, 1, 1, &custom)
            .is_err()
    );

    // Invalid payload likewise errors, without falling back to defaults.
    store
        .db()
        .execute(
            "INSERT INTO task_review_risks(task_id,generation,risks) VALUES(?1,1,'[{\"id\":\"R1\"}]')",
            [&task.id],
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.review_risk_binding(&task.id, 1).is_err());
    assert!(store.review_risk_binding_for_turn(&marked.id).is_err());
    assert!(
        store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation,
                task: &task.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&task.plan_id),
                expected_generation: 1
            })
            .is_err()
    );

    // Unpaired metadata: a pin without its marker is an error.
    store
        .db()
        .execute(
            "DELETE FROM task_review_risk_bindings WHERE task_id=?1 AND generation=1",
            [&task.id],
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.review_risk_binding(&task.id, 1).is_err());
    assert!(
        store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation,
                task: &task.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&task.plan_id),
                expected_generation: 1
            })
            .is_err()
    );

    // Empty pins are valid and durable for marked turns.
    let empty_task = make_task(&store, &conversation, "empty-legacy");
    assert_eq!(
        store
            .get_or_pin_review_risks(&empty_task.id, 0, 0, &[])
            .unwrap(),
        Vec::<ReviewRiskSelection>::new()
    );
    let empty_turn = store
        .start_review_turn_marked(ReviewTurnRequest {
            conversation: &conversation,
            task: &empty_task.id,
            provider: "fixture",
            upto_message: 0,
            plan_id: Some(&empty_task.plan_id),
            expected_generation: 0,
        })
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        store.review_risk_binding_for_turn(&empty_turn.id).unwrap(),
        ReviewRiskBinding::Pinned(vec![])
    );

    // The legacy default-only turn path still works for fresh reviews.
    let fresh = make_task(&store, &conversation, "fresh-legacy");
    let fresh_turn = store
        .start_turn(
            &conversation,
            &format!("reviewer:{}", fresh.id),
            "fixture",
            0,
            Some(&fresh.plan_id),
        )
        .unwrap();
    store
        .finish_turn(&fresh_turn.id, TurnStatus::Done, None)
        .unwrap();
    assert_eq!(
        store.review_risk_binding(&fresh.id, 0).unwrap(),
        ReviewRiskBinding::Legacy(default_selection(&fresh))
    );

    // A marked turn whose generation marker and pin are both deleted
    // errors instead of falling back to legacy defaults; the turn
    // binding row alone is not a legacy registration.
    {
        let both = make_task(&store, &conversation, "both-deleted");
        let custom = vec![sel("R900", "custom text")];
        store
            .get_or_pin_review_risks(&both.id, 0, 0, &custom)
            .unwrap();
        let turn = store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation,
                task: &both.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&both.plan_id),
                expected_generation: 0,
            })
            .unwrap();
        assert_eq!(
            store.review_risk_binding_for_turn(&turn.id).unwrap(),
            ReviewRiskBinding::Pinned(custom.clone())
        );
        store
            .db()
            .execute(
                "DELETE FROM task_review_risk_bindings WHERE task_id=?1",
                [&both.id],
            )
            .unwrap();
        store
            .db()
            .execute("DELETE FROM task_review_risks WHERE task_id=?1", [&both.id])
            .unwrap();
        assert!(
            store.review_risk_binding_for_turn(&turn.id).is_err(),
            "marked turn with both generation rows deleted must error, not fall back to legacy"
        );
        assert!(store.review_risk_binding(&both.id, 0).is_err());
        assert!(
            store
                .start_review_turn_marked(ReviewTurnRequest {
                    conversation: &conversation,
                    task: &both.id,
                    provider: "fixture",
                    upto_message: 0,
                    plan_id: Some(&both.plan_id),
                    expected_generation: 0
                })
                .is_err()
        );
        assert!(
            store
                .get_or_pin_review_risks(&both.id, 0, 0, &custom)
                .is_err()
        );
        store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    }

    // Deletion cleans markers and pins, including turn bindings.
    for turn in [&marked.id, &empty_turn.id] {
        store.finish_turn(turn, TurnStatus::Done, None).unwrap();
    }
    store.delete_session(&conversation).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    for table in [
        "task_review_risks",
        "task_review_risk_bindings",
        "turn_review_risk_bindings",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table} must be cleaned with the conversation"
        );
    }
}

/// A review verdict that accounts for every obligation with `ok`.
fn all_ok(obligations: &[(String, String)]) -> crate::lean::tasks::Verdict {
    crate::lean::tasks::Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: false,
        findings: Vec::new(),
        coverage: obligations
            .iter()
            .map(|(id, _)| (id.clone(), json!({"status": "ok", "note": "x"})))
            .collect(),
    }
}

fn finding(id: &str, check: &str, severity: &str) -> Value {
    json!({"id": id, "check": check, "severity": severity, "issue": "x", "where": "x"})
}

fn review_error(
    contract: &crate::lean::tasks::TaskContract,
    selected: &[(String, String)],
    verdict: crate::lean::tasks::Verdict,
) -> Option<String> {
    crate::lean::turn_result::TurnResult::Review {
        report: "x".into(),
        verdict,
    }
    .validate_task_with_selection(contract, true, selected)
    .err()
    .map(|error| error.to_string())
}

fn assert_large_catalog_verdict_rules(
    contract: &crate::lean::tasks::TaskContract,
    selected: &[(String, String)],
) {
    let obligations = crate::lean::tasks::review_obligations(contract, selected);
    let error = |verdict| review_error(contract, selected, verdict).unwrap();
    let (first, last) = (&selected[0].0, &selected[selected.len() - 1].0);

    // Missing checks are named in obligation order, not in map order.
    let mut verdict = all_ok(&obligations);
    verdict.coverage.remove(last);
    verdict.coverage.remove(first);
    assert!(error(verdict).ends_with(&format!("missing: {first}, {last}")));

    let mut verdict = all_ok(&obligations);
    verdict.findings = vec![finding("F1", first, "low"), finding("F1", last, "low")];
    assert!(error(verdict).contains("findings: duplicate id"));

    for check in [json!("R99999"), json!(7), Value::Null] {
        let mut verdict = all_ok(&obligations);
        let mut unknown = finding("F1", first, "low");
        unknown["check"] = check;
        verdict.findings = vec![unknown];
        assert!(error(verdict).contains("is not one of the check ids"));
    }

    // An issue needs a blocking finding once its check has any finding.
    let mut verdict = all_ok(&obligations);
    verdict.coverage[last.as_str()]["status"] = json!("issue");
    assert_eq!(review_error(contract, selected, verdict.clone()), None);
    verdict.findings = vec![finding("F1", last, "low")];
    assert!(error(verdict.clone()).contains(&format!("checks.{last}: issue blocks")));
    verdict.findings.push(finding("F2", last, "medium"));
    assert_eq!(review_error(contract, selected, verdict.clone()), None);
    verdict.approved = true;
    assert!(error(verdict.clone()).contains("approval contradicts blocking findings"));
    verdict.findings.clear();
    assert!(error(verdict.clone()).contains("approval contradicts unsettled checks"));
    verdict.approved = false;
    verdict.coverage[last.as_str()]["status"] = json!("ok");
    verdict.findings = vec![finding("F1", last, "high")];
    assert!(error(verdict).contains("finding F1 is high but its check is ok"));
}

fn assert_large_catalog_settlement(
    contract: &crate::lean::tasks::TaskContract,
    selected: &[(String, String)],
) {
    let obligations = crate::lean::tasks::obligations_for(contract, selected);
    let mut verdict = all_ok(&obligations);
    verdict.approved = true;
    let (skipped, unsettled) = obligations.split_at(2);
    for (id, _) in skipped {
        verdict.coverage.remove(id);
    }
    for (index, (id, _)) in unsettled.iter().enumerate() {
        verdict.coverage[id.as_str()]["status"] = json!(["issue", "blocked"][index % 2]);
        let severity = ["low", "critical", "high", "medium"][index % 4];
        verdict
            .findings
            .push(finding(&format!("F{index}"), id, severity));
    }
    let reported = verdict.findings.clone();

    let missing = crate::lean::tasks::settle(&mut verdict, &obligations);

    assert_eq!(missing, skipped.iter().collect::<Vec<_>>());
    assert!(!verdict.approved);
    assert_eq!(verdict.findings[..reported.len()], reported[..]);
    let added = &verdict.findings[reported.len()..];
    assert_eq!(added[0]["where"], "verdict");
    assert_eq!(added[0]["severity"], "high");
    // Only the checks whose finding was low get one more, in obligation order.
    let expected: Vec<_> = unsettled
        .iter()
        .step_by(4)
        .map(|(id, _)| format!("check:{id}"))
        .collect();
    let ids: Vec<_> = added[1..]
        .iter()
        .map(|finding| finding["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, expected);
    assert!(
        added[1..]
            .iter()
            .all(|finding| finding["severity"] == "medium")
    );
}

/// An empty risk selection still owes the goal and the authored criteria, and
/// leaves no extra room for discretionary bytes.
fn assert_goal_and_criteria_without_risks(contract: &crate::lean::tasks::TaskContract) {
    let obligations = crate::lean::tasks::review_obligations(contract, &[]);
    assert!(obligations.len() > 1);
    assert_eq!(review_error(contract, &[], all_ok(&obligations)), None);
    for (id, _) in &obligations {
        let mut verdict = all_ok(&obligations);
        verdict.coverage.remove(id);
        let error = review_error(contract, &[], verdict).unwrap();
        assert!(error.ends_with(&format!("missing: {id}")), "{error}");
    }
    let mut verdict = all_ok(&obligations);
    verdict.coverage["goal"]["note"] = json!("x".repeat(256 * 1024));
    let error = review_error(contract, &[], verdict).unwrap();
    assert!(error.contains("exceeds 256 KiB"), "{error}");
}
