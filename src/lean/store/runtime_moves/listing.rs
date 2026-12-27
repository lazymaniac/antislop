use super::*;
use rusqlite::Row;
use std::collections::BTreeMap;

impl Store {
    pub(in crate::lean::store) fn listed<T>(
        &self,
        query: &str,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let db = self.db();
        let mut statement = db.prepare(query)?;
        let rows = statement.query_map([], read)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn checkout_names(&self) -> Result<Vec<String>> {
        self.listed(
            "SELECT name FROM runtime_names WHERE namespace='checkout'
             UNION SELECT legacy FROM runtime_names
             WHERE namespace='checkout' AND legacy IS NOT NULL
             UNION SELECT target FROM runtime_names
             WHERE namespace='checkout' AND target IS NOT NULL",
            |row| row.get(0),
        )
    }

    pub(in crate::lean) fn pending_repairs(&self) -> Result<Vec<PendingRepair>> {
        self.listed(
            "SELECT former,current FROM runtime_moves WHERE done=0 ORDER BY current",
            |row| {
                Ok(PendingRepair {
                    former: row.get::<_, String>(0)?.into(),
                    current: row.get::<_, String>(1)?.into(),
                })
            },
        )
    }

    pub(in crate::lean) fn pending_runtime_names(&self) -> Result<Vec<PendingName>> {
        self.listed(
            "SELECT namespace,identity,name,target FROM runtime_names
             WHERE target IS NOT NULL
             ORDER BY detail IS NOT NULL, rowid",
            |row| {
                let namespace = match row.get::<_, String>(0)?.as_str() {
                    "plan" => Namespace::Plan,
                    "session" => Namespace::Session,
                    _ => Namespace::Checkout,
                };
                Ok(PendingName {
                    namespace,
                    identity: row.get(1)?,
                    name: row.get(2)?,
                    target: row.get(3)?,
                })
            },
        )
    }

    pub(in crate::lean) fn recorded_projects(&self) -> Result<BTreeMap<String, String>> {
        let rows = self.listed("SELECT project,identity FROM project_identities", |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.into_iter().collect())
    }

    pub(in crate::lean) fn conversation_projects(&self) -> Result<Vec<String>> {
        self.listed("SELECT DISTINCT project FROM conversations", |row| {
            row.get(0)
        })
    }

    pub(in crate::lean) fn plan_spec_ids(&self) -> Result<Vec<(String, String)>> {
        self.listed(
            "SELECT plan_id,json_extract(spec,'$.id') FROM tasks
             WHERE CASE WHEN json_valid(spec) THEN json_type(spec,'$.id') END='text'",
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub(in crate::lean) fn plan_ids(&self) -> Result<Vec<String>> {
        self.listed("SELECT id FROM plans", |row| row.get(0))
    }

    pub(in crate::lean) fn run_directories(&self) -> Result<Vec<(String, PathBuf)>> {
        self.listed(
            "SELECT DISTINCT c.project,r.cwd FROM run_contexts r
             JOIN turns t ON t.id=r.turn_id JOIN conversations c ON c.id=t.conversation_id",
            |row| Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?))),
        )
    }
}
