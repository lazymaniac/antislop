use super::*;
use crate::lean::core::worktree::paths::task_path_component;
use crate::lean::tasks::valid_checkout_name;

/// SQL expression matching [`CheckoutIdentity::task`] for a `tasks` row aliased
/// as `t`. Uses `CAST(... AS BLOB)` so `length()` returns UTF-8 byte length.
pub(in crate::lean::store) const TASK_IDENTITY_SQL: &str = "'4:task:' || length(CAST(t.plan_id AS BLOB)) || ':' || t.plan_id || ':' || length(CAST(t.id AS BLOB)) || ':' || t.id";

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
    allocate(tx, &NameRequest::new(Namespace::Checkout, &identity, label))
}

pub(super) struct StoredTask {
    pub(super) id: String,
    plan: String,
    spec: String,
}

/// Backfills any task lacking a `runtime_names` row using the legacy
/// `checkout_component` formula (`<checkout_name>-<64 hex of hash(plan:id)>` or
/// the raw task ID without a label) as `name` and a compact `target`. One
/// invalid historical row is skipped so it cannot stop the database from
/// opening.
pub(in crate::lean::store) fn backfill_tasks(tx: &Transaction<'_>) -> Result<()> {
    for task in unnamed_tasks(tx)? {
        let identity = CheckoutIdentity::task(&task.plan, &task.id);
        let _ = adopt_legacy_task(tx, &identity, &task);
    }
    Ok(())
}

/// In order of creation, which decides who gets the wider of two colliding names.
pub(super) fn unnamed_tasks(tx: &Transaction<'_>) -> Result<Vec<StoredTask>> {
    let mut statement = tx.prepare(&format!(
        "SELECT id,plan_id,spec FROM tasks t WHERE NOT EXISTS(\
         SELECT 1 FROM runtime_names r \
         WHERE r.namespace='checkout' AND r.identity={TASK_IDENTITY_SQL}) \
         ORDER BY created_ms ASC, rowid ASC"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(StoredTask {
            id: row.get(0)?,
            plan: row.get(1)?,
            spec: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn adopt_legacy_task(tx: &Transaction<'_>, identity: &str, task: &StoredTask) -> Result<()> {
    let spec = serde_json::from_str(&task.spec)?;
    let (legacy, label) = legacy_task_checkout(&task.plan, &task.id, &spec)?;
    let request = NameRequest::new(Namespace::Checkout, identity, label);
    adopt(tx, &request, &legacy).map(drop)
}

fn legacy_task_checkout<'a>(
    plan_id: &str,
    id: &str,
    spec: &'a Value,
) -> Result<(String, Option<&'a str>)> {
    let id = task_path_component(id)?;
    let Some(label) = spec.get("checkout_name") else {
        return Ok((id.to_owned(), None));
    };
    let label = label
        .as_str()
        .filter(|label| valid_checkout_name(label))
        .ok_or_else(|| Error::Invalid(format!("task {id} has an invalid writer checkout name")))?;
    let unique = hash(format!("{plan_id}:{id}").as_bytes());
    Ok((format!("{label}-{unique}"), Some(label)))
}
