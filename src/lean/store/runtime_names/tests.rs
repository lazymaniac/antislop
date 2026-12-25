use super::*;
use crate::config::Config;
use crate::id;
use crate::lean::Core;
use crate::lean::store::RevisionLease;
use crate::lean::tasks::TaskContract;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs::create_dir_all;

fn writer_spec(id: &str, checkout_name: &str) -> Value {
    json!({
        "id": id,
        "title": format!("Task {id}"),
        "checkout_name": checkout_name,
        "acceptance_criteria": [{"id": "C1", "text": "Verified"}],
        "goal": "Implement change",
        "change_kind": "code",
        "kind": "implementation",
        "reviewer": {"summary": "Check change"}
    })
}

fn with_fixed_digest<'a>(identity: &'a str, label: &'a str) -> NameRequest<'a> {
    NameRequest {
        digest: &|_| "a".repeat(64),
        ..NameRequest::new(Namespace::Checkout, identity, Some(label))
    }
}

#[test]
fn checkout_identities_are_length_framed_and_collision_free() {
    assert_ne!(
        CheckoutIdentity::task("a:b", "c"),
        CheckoutIdentity::task("a", "b:c")
    );
    assert_ne!(
        CheckoutIdentity::base("1:a", "b"),
        CheckoutIdentity::base("1", "a:b")
    );
    let (plan, task) = ("plan:1".to_owned(), "task:2".to_owned());
    let samples = [
        (
            CheckoutIdentity::task(&plan, &task),
            CheckoutIdentity::Task {
                plan: plan.clone(),
                task: task.clone(),
            },
        ),
        (
            CheckoutIdentity::writer(&task, 3),
            CheckoutIdentity::Writer {
                task: task.clone(),
                generation: 3,
            },
        ),
        (
            CheckoutIdentity::base(&plan, "spec:a:b"),
            CheckoutIdentity::Base {
                plan,
                spec: "spec:a:b".into(),
            },
        ),
        (
            CheckoutIdentity::resume(&task, 4),
            CheckoutIdentity::Resume {
                task: task.clone(),
                generation: 4,
            },
        ),
        (
            CheckoutIdentity::view(&task, "review", 4, 2),
            CheckoutIdentity::View {
                task,
                kind: "review".into(),
                generation: 4,
                round: 2,
            },
        ),
    ];
    for (encoded, identity) in samples {
        assert_eq!(CheckoutIdentity::decode(&encoded), Some(identity));
    }
}

#[test]
fn proposed_and_revised_tasks_allocate_compact_names_and_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("core.db");
    let store = Store::open(&db_path).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let scope = store
        .create_scope(&conversation, "Deliver compact names")
        .unwrap();

    let proposed = store
        .add_plan(&conversation, &[writer_spec("t1", "fix-login")])
        .unwrap();
    let plan_id = proposed[0].plan_id.clone();
    store
        .bind_plan_scope(&conversation, &plan_id, &scope.id)
        .unwrap();

    assert!(names::is_compact(&proposed[0].checkout));
    assert!(proposed[0].checkout.starts_with("fix-login-"));
    assert_eq!(
        store.plan(&plan_id).unwrap()[0].checkout,
        proposed[0].checkout
    );
    assert_eq!(
        store.task_by_id(&proposed[0].id).unwrap().unwrap().checkout,
        proposed[0].checkout
    );

    let existing_spec: TaskContract = serde_json::from_value(proposed[0].spec.clone()).unwrap();
    let added_spec: TaskContract =
        serde_json::from_value(writer_spec("t2", "add-registry")).unwrap();
    let specs = vec![existing_spec, added_spec.clone()];
    let revision = PlanRevision {
        scope: None,
        plan: plan_id.clone(),
        base_revision: 0,
        reason: "Add second task".into(),
        tasks: vec![added_spec],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let (request, _) = store
        .reserve_revision_job(&conversation, "add-task", &revision)
        .unwrap();
    store
        .apply_plan_revision(
            &conversation,
            &revision,
            &proposed,
            &specs,
            &BTreeSet::new(),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();

    let after_revision = store.plan(&plan_id).unwrap();
    assert_eq!(after_revision.len(), 2);
    assert_eq!(after_revision[0].checkout, proposed[0].checkout);
    assert!(names::is_compact(&after_revision[1].checkout));
    assert!(after_revision[1].checkout.starts_with("add-registry-"));
    assert_eq!(
        store
            .task_by_id(&after_revision[1].id)
            .unwrap()
            .unwrap()
            .checkout,
        after_revision[1].checkout
    );

    let expected: Vec<(String, String)> = after_revision
        .iter()
        .map(|task| (task.id.clone(), task.checkout.clone()))
        .collect();
    drop(store);

    let reopened = Store::open(&db_path).unwrap();
    let reloaded = reopened.plan(&plan_id).unwrap();
    let actual: Vec<(String, String)> = reloaded
        .iter()
        .map(|task| (task.id.clone(), task.checkout.clone()))
        .collect();
    assert_eq!(actual, expected);
    for (id, checkout) in &expected {
        assert_eq!(
            reopened.task_by_id(id).unwrap().unwrap().checkout,
            *checkout
        );
    }
}

#[test]
fn forced_digest_collision_widens_only_later_identity_and_respects_target_and_legacy() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("core.db");
    let store = Store::open(&db_path).unwrap();

    let first_id = CheckoutIdentity::task("plan-1", "task-1");
    let second_id = CheckoutIdentity::task("plan-1", "task-2");
    let third_id = CheckoutIdentity::task("plan-1", "task-3");
    let fourth_id = CheckoutIdentity::task("plan-1", "task-4");
    let fifth_id = CheckoutIdentity::task("plan-1", "task-5");

    let (first, second, third, fourth) = {
        let mut db = store.db();
        let tx = db.transaction().unwrap();
        let first = allocate(&tx, &with_fixed_digest(&first_id, "same")).unwrap();
        let second = allocate(&tx, &with_fixed_digest(&second_id, "same")).unwrap();
        // Mark width 20 as an existing `target` on an adopted row, and
        // width 24 as an existing `legacy` on another row.
        let adopted_id = CheckoutIdentity::task("plan-1", "adopted");
        adopt(
            &tx,
            &with_fixed_digest(&adopted_id, "same"),
            "legacy-adopted-name",
        )
        .unwrap();
        // `adopted_id` took width 20 as its `target`.
        let adopted_target: String = tx
            .query_row(
                "SELECT target FROM runtime_names WHERE namespace='checkout' AND identity=?1",
                [&adopted_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(adopted_target, format!("same-{}", "a".repeat(20)));

        // `third_id` must skip width 12 (name), 16 (name), 20 (target) and land on width 24.
        let third = allocate(&tx, &with_fixed_digest(&third_id, "same")).unwrap();
        assert_eq!(third, format!("same-{}", "a".repeat(24)));

        // All 4 widths are now taken -> fourth must error.
        assert!(allocate(&tx, &with_fixed_digest(&fourth_id, "same")).is_err());

        // Also verify `legacy` blocks reuse in a fresh label.
        let legacy_holder = CheckoutIdentity::task("plan-1", "legacy-holder");
        tx.execute(
            "INSERT INTO runtime_names(namespace,identity,name,legacy) VALUES('checkout',?1,'other-111111111111',?2)",
            params![legacy_holder, format!("leg-{}", "a".repeat(12))],
        )
        .unwrap();
        let fourth = allocate(&tx, &with_fixed_digest(&fifth_id, "leg")).unwrap();
        assert_eq!(fourth, format!("leg-{}", "a".repeat(16)));

        tx.commit().unwrap();
        (first, second, third, fourth)
    };

    assert_eq!(first, format!("same-{}", "a".repeat(12)));
    assert_eq!(second, format!("same-{}", "a".repeat(16)));
    assert_eq!(third, format!("same-{}", "a".repeat(24)));
    assert_eq!(fourth, format!("leg-{}", "a".repeat(16)));

    drop(store);
    let reopened = Store::open(&db_path).unwrap();
    assert_eq!(
        reopened
            .runtime_name_owner(Namespace::Checkout, &first)
            .unwrap()
            .map(|o| o.identity),
        Some(first_id)
    );
    assert_eq!(
        reopened
            .runtime_name_owner(Namespace::Checkout, &second)
            .unwrap()
            .map(|o| o.identity),
        Some(second_id)
    );
}

#[test]
fn backfill_adopts_unregistered_tasks_is_idempotent_and_skips_invalid_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("core.db");
    let store = Store::open(&db_path).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;

    let plan_id = id();
    let named_id = id();
    let unnamed_id = id();
    let bad_json_id = id();
    let bad_label_id = id();
    let bad_short_id = "bad";

    {
        let db = store.db();
        db.execute(
            "INSERT INTO plans(id,conversation_id,created_ms) VALUES(?1,?2,1)",
            params![plan_id, conversation],
        )
        .unwrap();
        db.execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,0,?4,'queued',1)",
            params![named_id, conversation, plan_id, writer_spec("t1", "legacy-fix").to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,1,?4,'queued',2)",
            params![unnamed_id, conversation, plan_id, json!({"id": "t2", "title": "Old"}).to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,2,'{not json','queued',3)",
            params![bad_json_id, conversation, plan_id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,3,?4,'queued',4)",
            params![bad_label_id, conversation, plan_id, json!({"id": "t4", "checkout_name": "INVALID!"}).to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO tasks(id,conversation_id,plan_id,position,spec,status,created_ms) VALUES(?1,?2,?3,4,?4,'queued',5)",
            params![bad_short_id, conversation, plan_id, json!({"id": "t5"}).to_string()],
        )
        .unwrap();
    }
    drop(store);

    let expected_named_legacy = format!(
        "legacy-fix-{}",
        hash(format!("{plan_id}:{named_id}").as_bytes())
    );

    // First reopen runs backfill and does not fail on invalid historical rows.
    let reopened = Store::open(&db_path).unwrap();
    let named_task = reopened.task_by_id(&named_id).unwrap().unwrap();
    let unnamed_task = reopened.task_by_id(&unnamed_id).unwrap().unwrap();
    assert_eq!(named_task.checkout, expected_named_legacy);
    assert_eq!(unnamed_task.checkout, unnamed_id);

    let named_owner = reopened
        .runtime_name_owner(Namespace::Checkout, &expected_named_legacy)
        .unwrap()
        .expect("named task backfilled");
    assert_eq!(
        named_owner.identity,
        CheckoutIdentity::task(&plan_id, &named_id)
    );
    let named_target = named_owner.target.clone().expect("compact target");
    assert!(names::is_compact(&named_target));
    assert!(named_target.starts_with("legacy-fix-"));

    let unnamed_owner = reopened
        .runtime_name_owner(Namespace::Checkout, &unnamed_id)
        .unwrap()
        .expect("unnamed task backfilled");
    assert_eq!(
        unnamed_owner.identity,
        CheckoutIdentity::task(&plan_id, &unnamed_id)
    );
    let unnamed_target = unnamed_owner.target.clone().expect("compact target");
    assert!(names::is_compact(&unnamed_target));
    assert!(unnamed_target.starts_with("task-"));

    let snapshot_first = {
        let db = reopened.db();
        let mut stmt = db
            .prepare("SELECT namespace,identity,name,target,legacy,detail FROM runtime_names ORDER BY namespace,identity")
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .unwrap()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap()
    };
    assert_eq!(snapshot_first.len(), 2);
    drop(reopened);

    // Second reopen changes nothing.
    let second = Store::open(&db_path).unwrap();
    let snapshot_second = {
        let db = second.db();
        let mut stmt = db
            .prepare("SELECT namespace,identity,name,target,legacy,detail FROM runtime_names ORDER BY namespace,identity")
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .unwrap()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap()
    };
    assert_eq!(snapshot_second, snapshot_first);
}

#[test]
fn delete_session_retains_runtime_names_and_reserves_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;

    let tasks = store
        .add_plan(&conversation, &[writer_spec("t1", "keep-me")])
        .unwrap();
    let reserved_name = tasks[0].checkout.clone();
    let reserved_identity = CheckoutIdentity::task(&tasks[0].plan_id, &tasks[0].id);

    store.delete_session(&conversation).unwrap();
    assert!(store.conversation(&conversation).is_err());

    let owner = store
        .runtime_name_owner(Namespace::Checkout, &reserved_name)
        .unwrap()
        .expect("registry row retained after session delete");
    assert_eq!(owner.identity, reserved_identity);

    // A new identity whose digest matches the reserved name's digest must not receive it.
    let reserved_digest = reserved_name
        .strip_prefix("keep-me-")
        .expect("compact prefix");
    let colliding_digest = format!(
        "{reserved_digest}{}",
        "0".repeat(64 - reserved_digest.len())
    );
    let new_identity = CheckoutIdentity::task("other-plan", "other-task");
    let next_name = {
        let mut db = store.db();
        let tx = db.transaction().unwrap();
        let name = allocate(
            &tx,
            &NameRequest {
                digest: &|_| colliding_digest.clone(),
                ..NameRequest::new(Namespace::Checkout, &new_identity, Some("keep-me"))
            },
        )
        .unwrap();
        tx.commit().unwrap();
        name
    };
    assert_ne!(next_name, reserved_name);
    assert_eq!(next_name, format!("keep-me-{}", &colliding_digest[..16]));
}

#[test]
fn owner_matches_only_exact_names_and_task_serialization_and_freshness_are_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("repo");
    create_dir_all(&project).unwrap();
    let state = dir.path().join("state");
    let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
    let core = Core::open(&state, config).unwrap();
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap()
        .id;

    let tasks = core
        .store
        .add_plan(&conversation, &[writer_spec("t1", "exact-match")])
        .unwrap();
    let task = tasks[0].clone();
    let identity = CheckoutIdentity::task(&task.plan_id, &task.id);

    // Attach a legacy name to verify exact match on both current and legacy.
    let legacy_name = format!("exact-match-{}", "b".repeat(64));
    core.store
        .db()
        .execute(
            "UPDATE runtime_names SET legacy=?1 WHERE namespace='checkout' AND identity=?2",
            params![legacy_name, identity],
        )
        .unwrap();

    assert_eq!(
        core.store
            .runtime_name_owner(Namespace::Checkout, &task.checkout)
            .unwrap()
            .map(|o| o.identity),
        Some(identity.clone())
    );
    assert_eq!(
        core.store
            .runtime_name_owner(Namespace::Checkout, &legacy_name)
            .unwrap()
            .map(|o| o.identity),
        Some(identity)
    );
    // Shortened prefixes must never match.
    let current_prefix = &task.checkout[..task.checkout.len() - 1];
    let legacy_prefix = &legacy_name[..legacy_name.len() - 1];
    assert!(
        core.store
            .runtime_name_owner(Namespace::Checkout, current_prefix)
            .unwrap()
            .is_none()
    );
    assert!(
        core.store
            .runtime_name_owner(Namespace::Checkout, legacy_prefix)
            .unwrap()
            .is_none()
    );

    // Serialized Task omits `checkout` and is unchanged when `checkout` varies.
    let mut altered = task.clone();
    altered.checkout = "different-name-1234567890ab".into();
    let serialized_original = serde_json::to_value(&task).unwrap();
    let serialized_altered = serde_json::to_value(&altered).unwrap();
    assert!(serialized_original.get("checkout").is_none());
    assert_eq!(serialized_original, serialized_altered);

    // Freshness token is unchanged when `checkout` varies.
    let token_original = core
        .freshness_for_task(&conversation, &task.plan_id, &task)
        .unwrap();
    let token_altered = core
        .freshness_for_task(&conversation, &task.plan_id, &altered)
        .unwrap();
    assert_eq!(token_original, token_altered);
}
