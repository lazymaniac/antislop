//! Durable registry mapping full runtime identities to generated names.

use super::*;
use crate::lean::core::worktree::paths::task_path_component;
use crate::lean::names;
use crate::lean::tasks::valid_checkout_name;
use crate::{hash, require};
use rusqlite::Transaction;

#[path = "session_names.rs"]
mod session_names;
pub(in crate::lean) use session_names::session_branch_identity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(in crate::lean) enum Namespace {
    Checkout,
    Session,
    Plan,
}

impl Namespace {
    pub(in crate::lean) fn as_str(self) -> &'static str {
        match self {
            Self::Checkout => "checkout",
            Self::Session => "session",
            Self::Plan => "plan",
        }
    }
}

/// Full identity record returned by [`owner`] on an exact name match.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(in crate::lean) struct Owner {
    pub namespace: Namespace,
    pub identity: String,
    pub name: String,
    pub target: Option<String>,
    pub legacy: Option<String>,
}

/// Checkout identities sharing the `checkout` namespace (both `worktrees/`
/// directories and `antislop/` branches).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(in crate::lean) enum CheckoutIdentity {
    /// Writer checkout shared by all turns of a task.
    Task { plan: String, task: String },
    /// Old per-generation writer checkout named `<task id>-gN`.
    Writer { task: String, generation: i64 },
    /// Scratch checkout for a plan base.
    Base { plan: String, spec: String },
    /// Scratch checkout for resuming a task generation.
    Resume { task: String, generation: i64 },
    /// Review and observation views.
    View {
        task: String,
        kind: String,
        generation: i64,
        round: u32,
    },
}

#[allow(dead_code)]
impl CheckoutIdentity {
    pub(in crate::lean) fn task(plan: &str, task: &str) -> String {
        encode_identity(&["task", plan, task])
    }

    pub(in crate::lean) fn writer(task: &str, generation: i64) -> String {
        let generation = generation.to_string();
        encode_identity(&["writer", task, &generation])
    }

    pub(in crate::lean) fn base(plan: &str, spec: &str) -> String {
        encode_identity(&["base", plan, spec])
    }

    pub(in crate::lean) fn resume(task: &str, generation: i64) -> String {
        let generation = generation.to_string();
        encode_identity(&["resume", task, &generation])
    }

    pub(in crate::lean) fn view(task: &str, kind: &str, generation: i64, round: u32) -> String {
        let generation = generation.to_string();
        let round = round.to_string();
        encode_identity(&["view", task, kind, &generation, &round])
    }

    pub(in crate::lean) fn encode(&self) -> String {
        match self {
            Self::Task { plan, task } => Self::task(plan, task),
            Self::Writer { task, generation } => Self::writer(task, *generation),
            Self::Base { plan, spec } => Self::base(plan, spec),
            Self::Resume { task, generation } => Self::resume(task, *generation),
            Self::View {
                task,
                kind,
                generation,
                round,
            } => Self::view(task, kind, *generation, *round),
        }
    }

    pub(in crate::lean) fn decode(encoded: &str) -> Option<Self> {
        let parts = decode_identity(encoded)?;
        match parts.as_slice() {
            ["task", plan, task] => Some(Self::Task {
                plan: (*plan).to_owned(),
                task: (*task).to_owned(),
            }),
            ["writer", task, generation] => Some(Self::Writer {
                task: (*task).to_owned(),
                generation: generation.parse().ok()?,
            }),
            ["base", plan, spec] => Some(Self::Base {
                plan: (*plan).to_owned(),
                spec: (*spec).to_owned(),
            }),
            ["resume", task, generation] => Some(Self::Resume {
                task: (*task).to_owned(),
                generation: generation.parse().ok()?,
            }),
            ["view", task, kind, generation, round] => Some(Self::View {
                task: (*task).to_owned(),
                kind: (*kind).to_owned(),
                generation: generation.parse().ok()?,
                round: round.parse().ok()?,
            }),
            _ => None,
        }
    }
}

/// Length-framed identity encoding so parts containing separators (`:`) or
/// digits can never collide.
pub(in crate::lean) fn encode_identity(parts: &[&str]) -> String {
    let mut encoded = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            encoded.push(':');
        }
        encoded.push_str(&format!("{}:{}", part.len(), part));
    }
    encoded
}

#[allow(dead_code)]
pub(in crate::lean) fn decode_identity(mut encoded: &str) -> Option<Vec<&str>> {
    if encoded.is_empty() {
        return Some(Vec::new());
    }
    let mut parts = Vec::new();
    loop {
        let (len_str, rest) = encoded.split_once(':')?;
        let len: usize = len_str.parse().ok()?;
        let part = rest.get(..len)?;
        parts.push(part);
        let tail = &rest[len..];
        if tail.is_empty() {
            return Some(parts);
        }
        encoded = tail.strip_prefix(':')?;
    }
}

/// SQL expression matching [`CheckoutIdentity::task`] for a `tasks` row aliased
/// as `t`. Uses `CAST(... AS BLOB)` so `length()` returns UTF-8 byte length.
pub(super) const TASK_IDENTITY_SQL: &str = "'4:task:' || length(CAST(t.plan_id AS BLOB)) || ':' || t.plan_id || ':' || length(CAST(t.id AS BLOB)) || ':' || t.id";

/// Gets the existing name for `(namespace, identity)` or inserts a new compact
/// name. On a clash with any existing `name`, `target` or `legacy` in the
/// namespace, the later identity widens to the next digest width; if all widths
/// clash, returns an error.
pub(in crate::lean) fn allocate(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
    label: Option<&str>,
) -> Result<String> {
    allocate_with_digest(tx, namespace, identity, label, |id| hash(id))
}

fn allocate_with_digest(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
    label: Option<&str>,
    digest: impl Fn(&str) -> String,
) -> Result<String> {
    if let Some(existing) = lookup_name(tx, namespace, identity)? {
        return Ok(existing);
    }
    let name = choose_compact(tx, namespace, identity, label, None, &digest)?;
    tx.execute(
        "INSERT INTO runtime_names(namespace,identity,name) VALUES(?1,?2,?3)",
        params![namespace.as_str(), identity, name],
    )?;
    Ok(name)
}

/// Adopts a resource that already exists under `legacy_name`: records
/// `name = legacy_name` and `target = compact name`. Idempotent if
/// `(namespace, identity)` is already registered.
pub(in crate::lean) fn adopt(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
    legacy_name: &str,
    label: Option<&str>,
) -> Result<String> {
    adopt_with_digest(tx, namespace, identity, legacy_name, label, |id| hash(id))
}

fn adopt_with_digest(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
    legacy_name: &str,
    label: Option<&str>,
    digest: impl Fn(&str) -> String,
) -> Result<String> {
    if let Some(existing) = lookup_name(tx, namespace, identity)? {
        return Ok(existing);
    }
    let target = choose_compact(tx, namespace, identity, label, Some(legacy_name), &digest)?;
    tx.execute(
        "INSERT INTO runtime_names(namespace,identity,name,target) VALUES(?1,?2,?3,?4)",
        params![namespace.as_str(), identity, legacy_name, target],
    )?;
    Ok(legacy_name.to_owned())
}

/// The committed name of `identity`: `legacy_name` is adopted when its
/// resource is `present`, otherwise a compact name is allocated.
pub(in crate::lean) fn register(
    store: &Store,
    namespace: Namespace,
    identity: &str,
    legacy_name: &str,
    present: bool,
    label: Option<&str>,
) -> Result<String> {
    let mut db = store.db();
    let tx = db.transaction()?;
    let name = if present {
        adopt(&tx, namespace, identity, legacy_name, label)?
    } else {
        allocate(&tx, namespace, identity, label)?
    };
    tx.commit()?;
    Ok(name)
}

/// Exact lookup by current `name`, `target`, or `legacy` name within
/// `namespace`. Never matches by prefix.
#[allow(dead_code)]
pub(in crate::lean) fn owner(
    db: &Connection,
    namespace: Namespace,
    name: &str,
) -> Result<Option<Owner>> {
    Ok(db
        .query_row(
            "SELECT identity,name,target,legacy FROM runtime_names
             WHERE namespace=?1 AND (name=?2 OR target=?2 OR legacy=?2)
             LIMIT 1",
            params![namespace.as_str(), name],
            |row| {
                Ok(Owner {
                    namespace,
                    identity: row.get(0)?,
                    name: row.get(1)?,
                    target: row.get(2)?,
                    legacy: row.get(3)?,
                })
            },
        )
        .optional()?)
}

#[allow(dead_code)]
impl Store {
    pub(in crate::lean) fn runtime_name_owner(
        &self,
        namespace: Namespace,
        name: &str,
    ) -> Result<Option<Owner>> {
        owner(&self.db(), namespace, name)
    }
}

/// Gives a pending migration another target: the first width that no row
/// holds and that `taken` does not report as in use outside the registry.
pub(in crate::lean) fn retarget(
    store: &Store,
    namespace: Namespace,
    identity: &str,
    taken: impl Fn(&str) -> Result<bool>,
) -> Result<String> {
    let mut db = store.db();
    let tx = db.transaction()?;
    let target: String = tx.query_row(
        "SELECT target FROM runtime_names WHERE namespace=?1 AND identity=?2",
        params![namespace.as_str(), identity],
        |row| row.get(0),
    )?;
    let label = target.rsplit_once('-').map(|(label, _)| label);
    for width in names::WIDTHS {
        let candidate = candidate_name(namespace, identity, label, &|id| hash(id), width);
        if name_in_use(&tx, namespace, &candidate)? || taken(&candidate)? {
            continue;
        }
        tx.execute(
            "UPDATE runtime_names SET target=?3 WHERE namespace=?1 AND identity=?2",
            params![namespace.as_str(), identity, candidate],
        )?;
        tx.commit()?;
        return Ok(candidate);
    }
    Err(Error::Invalid(format!(
        "no free compact name for {} identity {identity}",
        namespace.as_str()
    )))
}

/// Allocates the writer checkout name for a newly inserted task in the same
/// transaction as the `tasks` row.
pub(in crate::lean) fn allocate_task(
    tx: &Transaction<'_>,
    plan_id: &str,
    task_id: &str,
    spec: &Value,
) -> Result<String> {
    let identity = CheckoutIdentity::task(plan_id, task_id);
    let label = spec.get("checkout_name").and_then(Value::as_str);
    allocate(tx, Namespace::Checkout, &identity, label)
}

/// Backfills any task lacking a `runtime_names` row using the legacy
/// `checkout_component` formula (`<checkout_name>-<64 hex of hash(plan:id)>` or
/// the raw task ID without a label) as `name` and a compact `target`. One
/// invalid historical row is skipped so it cannot stop the database from
/// opening.
pub(super) fn backfill_tasks(tx: &Transaction<'_>) -> Result<()> {
    let rows = {
        let mut statement =
            tx.prepare("SELECT id,plan_id,spec FROM tasks ORDER BY created_ms ASC, rowid ASC")?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for (id, plan_id, spec_text) in rows {
        let identity = CheckoutIdentity::task(&plan_id, &id);
        if lookup_name(tx, Namespace::Checkout, &identity)?.is_some() {
            continue;
        }
        let Ok(spec) = serde_json::from_str::<Value>(&spec_text) else {
            continue;
        };
        let Ok((legacy, label)) = legacy_task_checkout(&plan_id, &id, &spec) else {
            continue;
        };
        let _ = adopt(
            tx,
            Namespace::Checkout,
            &identity,
            &legacy,
            label.as_deref(),
        );
    }
    Ok(())
}

fn legacy_task_checkout(plan_id: &str, id: &str, spec: &Value) -> Result<(String, Option<String>)> {
    let id = task_path_component(id)?;
    let Some(label) = spec.get("checkout_name") else {
        return Ok((id.to_owned(), None));
    };
    let label = label
        .as_str()
        .ok_or_else(|| Error::Invalid(format!("task {id} has an invalid writer checkout name")))?;
    require(
        valid_checkout_name(label),
        &format!("task {id} has an invalid writer checkout name"),
    )?;
    let unique = hash(format!("{plan_id}:{id}").as_bytes());
    Ok((format!("{label}-{unique}"), Some(label.to_owned())))
}

fn lookup_name(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT name FROM runtime_names WHERE namespace=?1 AND identity=?2",
            params![namespace.as_str(), identity],
            |row| row.get(0),
        )
        .optional()?)
}

fn name_in_use(tx: &Transaction<'_>, namespace: Namespace, candidate: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM runtime_names WHERE namespace=?1 AND (name=?2 OR target=?2 OR legacy=?2))",
        params![namespace.as_str(), candidate],
        |row| row.get(0),
    )?)
}

fn candidate_name(
    namespace: Namespace,
    identity: &str,
    label: Option<&str>,
    digest: &impl Fn(&str) -> String,
    width: usize,
) -> String {
    match (namespace, label) {
        (Namespace::Checkout, label) => {
            names::compact(label.unwrap_or(""), identity, digest, width)
        }
        (Namespace::Session | Namespace::Plan, Some(label)) if !label.is_empty() => {
            names::compact(label, identity, digest, width)
        }
        (Namespace::Session | Namespace::Plan, _) => names::compact_digest(identity, digest, width),
    }
}

fn choose_compact(
    tx: &Transaction<'_>,
    namespace: Namespace,
    identity: &str,
    label: Option<&str>,
    exclude: Option<&str>,
    digest: &impl Fn(&str) -> String,
) -> Result<String> {
    for width in names::WIDTHS {
        let candidate = candidate_name(namespace, identity, label, digest, width);
        if exclude == Some(candidate.as_str()) {
            continue;
        }
        if !name_in_use(tx, namespace, &candidate)? {
            return Ok(candidate);
        }
    }
    Err(Error::Invalid(format!(
        "all compact name widths collided for {} identity {}",
        namespace.as_str(),
        identity
    )))
}

#[cfg(test)]
mod tests {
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
        let samples = [
            CheckoutIdentity::Task {
                plan: "plan:1".into(),
                task: "task:2".into(),
            },
            CheckoutIdentity::Writer {
                task: "task:2".into(),
                generation: 3,
            },
            CheckoutIdentity::Base {
                plan: "plan:1".into(),
                spec: "spec:a:b".into(),
            },
            CheckoutIdentity::Resume {
                task: "task:2".into(),
                generation: 4,
            },
            CheckoutIdentity::View {
                task: "task:2".into(),
                kind: "review".into(),
                generation: 4,
                round: 2,
            },
        ];
        for sample in samples {
            let encoded = sample.encode();
            assert_eq!(CheckoutIdentity::decode(&encoded), Some(sample));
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
        let fixed_digest = |_: &str| "a".repeat(64);

        let first_id = CheckoutIdentity::task("plan-1", "task-1");
        let second_id = CheckoutIdentity::task("plan-1", "task-2");
        let third_id = CheckoutIdentity::task("plan-1", "task-3");
        let fourth_id = CheckoutIdentity::task("plan-1", "task-4");
        let fifth_id = CheckoutIdentity::task("plan-1", "task-5");

        let (first, second, third, fourth) = {
            let mut db = store.db();
            let tx = db.transaction().unwrap();
            let first = allocate_with_digest(
                &tx,
                Namespace::Checkout,
                &first_id,
                Some("same"),
                fixed_digest,
            )
            .unwrap();
            let second = allocate_with_digest(
                &tx,
                Namespace::Checkout,
                &second_id,
                Some("same"),
                fixed_digest,
            )
            .unwrap();
            // Mark width 20 as an existing `target` on an adopted row, and
            // width 24 as an existing `legacy` on another row.
            let adopted_id = CheckoutIdentity::task("plan-1", "adopted");
            adopt_with_digest(
                &tx,
                Namespace::Checkout,
                &adopted_id,
                "legacy-adopted-name",
                Some("same"),
                fixed_digest,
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
            let third = allocate_with_digest(
                &tx,
                Namespace::Checkout,
                &third_id,
                Some("same"),
                fixed_digest,
            )
            .unwrap();
            assert_eq!(third, format!("same-{}", "a".repeat(24)));

            // All 4 widths are now taken -> fourth must error.
            assert!(
                allocate_with_digest(
                    &tx,
                    Namespace::Checkout,
                    &fourth_id,
                    Some("same"),
                    fixed_digest
                )
                .is_err()
            );

            // Also verify `legacy` blocks reuse in a fresh label.
            let legacy_holder = CheckoutIdentity::task("plan-1", "legacy-holder");
            tx.execute(
                "INSERT INTO runtime_names(namespace,identity,name,legacy) VALUES('checkout',?1,'other-111111111111',?2)",
                params![legacy_holder, format!("leg-{}", "a".repeat(12))],
            )
            .unwrap();
            let fourth = allocate_with_digest(
                &tx,
                Namespace::Checkout,
                &fifth_id,
                Some("leg"),
                fixed_digest,
            )
            .unwrap();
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
            let name = allocate_with_digest(
                &tx,
                Namespace::Checkout,
                &new_identity,
                Some("keep-me"),
                |_| colliding_digest.clone(),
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
        let config = Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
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
}
