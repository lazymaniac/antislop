//! Durable registry mapping full runtime identities to generated names.

use super::*;
use crate::hash;
use crate::lean::names;
use rusqlite::{Row, Transaction};

#[path = "session_names.rs"]
mod session_names;
pub(in crate::lean) use session_names::session_branch_identity;
#[path = "runtime_names/identity.rs"]
mod identity;
pub(in crate::lean) use identity::CheckoutIdentity;
#[path = "runtime_names/task_names.rs"]
mod task_names;
pub(in crate::lean) use task_names::allocate_task;
pub(in crate::lean::store) use task_names::{TASK_IDENTITY_SQL, backfill_tasks};
#[cfg(test)]
#[path = "runtime_names/tests.rs"]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
pub(in crate::lean) struct Owner {
    pub namespace: Namespace,
    pub identity: String,
    pub name: String,
    pub target: Option<String>,
    pub legacy: Option<String>,
}

#[derive(Clone, Copy)]
pub(in crate::lean) struct NameRequest<'a> {
    pub(in crate::lean) namespace: Namespace,
    identity: &'a str,
    label: Option<&'a str>,
    digest: &'a dyn Fn(&str) -> String,
}

impl<'a> NameRequest<'a> {
    pub(in crate::lean) fn new(
        namespace: Namespace,
        identity: &'a str,
        label: Option<&'a str>,
    ) -> Self {
        Self {
            namespace,
            identity,
            label,
            digest: &|identity| hash(identity),
        }
    }

    fn registered(&self, tx: &Transaction<'_>) -> Result<Option<Owner>> {
        owner_by_identity(tx, self.namespace, self.identity)
    }

    fn compact(&self, width: usize) -> String {
        let label = match self.namespace {
            Namespace::Checkout => Some(self.label.unwrap_or("")),
            Namespace::Session | Namespace::Plan => self.label.filter(|label| !label.is_empty()),
        };
        match label {
            Some(label) => names::compact(label, self.identity, self.digest, width),
            None => names::compact_digest(self.identity, self.digest, width),
        }
    }

    fn first_free_name(
        &self,
        tx: &Transaction<'_>,
        taken: impl Fn(&str) -> Result<bool>,
    ) -> Result<String> {
        for width in names::WIDTHS {
            let candidate = self.compact(width);
            if owner(tx, self.namespace, &candidate)?.is_none() && !taken(&candidate)? {
                return Ok(candidate);
            }
        }
        Err(Error::Invalid(format!(
            "no free compact name for {} identity {}",
            self.namespace.as_str(),
            self.identity
        )))
    }
}

/// Gets the existing name for `(namespace, identity)` or inserts a new compact
/// name. On a clash with any existing `name`, `target` or `legacy` in the
/// namespace, the later identity widens to the next digest width; if all widths
/// clash, returns an error.
pub(in crate::lean) fn allocate(tx: &Transaction<'_>, request: &NameRequest<'_>) -> Result<String> {
    if let Some(existing) = request.registered(tx)? {
        return Ok(existing.name);
    }
    let name = request.first_free_name(tx, |_| Ok(false))?;
    tx.execute(
        "INSERT INTO runtime_names(namespace,identity,name) VALUES(?1,?2,?3)",
        params![request.namespace.as_str(), request.identity, name],
    )?;
    Ok(name)
}

/// Adopts a resource that already exists under `legacy_name`: records
/// `name = legacy_name` and `target = compact name`. Idempotent if
/// `(namespace, identity)` is already registered.
pub(in crate::lean) fn adopt(
    tx: &Transaction<'_>,
    request: &NameRequest<'_>,
    legacy_name: &str,
) -> Result<String> {
    if let Some(existing) = request.registered(tx)? {
        return Ok(existing.name);
    }
    let target = request.first_free_name(tx, |name| Ok(name == legacy_name))?;
    tx.execute(
        "INSERT INTO runtime_names(namespace,identity,name,target) VALUES(?1,?2,?3,?4)",
        params![
            request.namespace.as_str(),
            request.identity,
            legacy_name,
            target
        ],
    )?;
    Ok(legacy_name.to_owned())
}

/// The committed name of the requested identity: `legacy_name` is adopted when
/// its resource is `present`, otherwise a compact name is allocated.
pub(in crate::lean) fn register(
    store: &Store,
    request: &NameRequest<'_>,
    legacy_name: &str,
    present: bool,
) -> Result<String> {
    let mut db = store.db();
    let tx = db.transaction()?;
    let name = if present {
        adopt(&tx, request, legacy_name)?
    } else {
        allocate(&tx, request)?
    };
    tx.commit()?;
    Ok(name)
}

/// The columns that can hold a name, in the order [`owner`] prefers them.
const NAME_COLUMNS: [&str; 3] = ["name", "target", "legacy"];

/// Exact lookup by current `name`, `target`, or `legacy` name within
/// `namespace`. Never matches by prefix.
pub(in crate::lean) fn owner(
    db: &Connection,
    namespace: Namespace,
    name: &str,
) -> Result<Option<Owner>> {
    find(db, &NAME_COLUMNS, namespace, name)
}

fn owner_by_identity(
    db: &Connection,
    namespace: Namespace,
    identity: &str,
) -> Result<Option<Owner>> {
    find(db, &["identity"], namespace, identity)
}

/// One `SELECT` per column, because SQLite reads the whole namespace for an
/// `OR` over columns but searches an index for each part of a `UNION ALL`.
fn lookup_query(columns: &[&str]) -> String {
    let selects: Vec<String> = columns
        .iter()
        .map(|column| {
            format!(
                "SELECT identity,name,target,legacy FROM runtime_names \
                 WHERE namespace=?1 AND {column}=?2"
            )
        })
        .collect();
    format!("{} LIMIT 1", selects.join(" UNION ALL "))
}

fn find(
    db: &Connection,
    columns: &[&str],
    namespace: Namespace,
    value: &str,
) -> Result<Option<Owner>> {
    Ok(db
        .query_row(
            &lookup_query(columns),
            params![namespace.as_str(), value],
            |row| read_owner(namespace, row),
        )
        .optional()?)
}

/// Reads the columns `identity,name,target,legacy`.
fn read_owner(namespace: Namespace, row: &Row<'_>) -> rusqlite::Result<Owner> {
    Ok(Owner {
        namespace,
        identity: row.get(0)?,
        name: row.get(1)?,
        target: row.get(2)?,
        legacy: row.get(3)?,
    })
}

impl Store {
    pub(in crate::lean) fn runtime_name_owner(
        &self,
        namespace: Namespace,
        name: &str,
    ) -> Result<Option<Owner>> {
        owner(&self.db(), namespace, name)
    }

    pub(in crate::lean) fn checkout_identity(
        &self,
        name: &str,
    ) -> Result<Option<CheckoutIdentity>> {
        let owner = self.runtime_name_owner(Namespace::Checkout, name)?;
        Ok(owner.and_then(|owner| CheckoutIdentity::decode(&owner.identity)))
    }

    /// Every registered checkout, of all sessions.
    pub(in crate::lean) fn checkout_owners(&self) -> Result<Vec<Owner>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT identity,name,target,legacy FROM runtime_names WHERE namespace=?1")?;
        let namespace = Namespace::Checkout;
        let rows = statement.query_map([namespace.as_str()], |row| read_owner(namespace, row))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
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
    let target = NameRequest::new(namespace, identity, label).first_free_name(&tx, taken)?;
    tx.execute(
        "UPDATE runtime_names SET target=?3 WHERE namespace=?1 AND identity=?2",
        params![namespace.as_str(), identity, target],
    )?;
    tx.commit()?;
    Ok(target)
}
