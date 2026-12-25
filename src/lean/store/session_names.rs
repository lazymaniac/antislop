use super::{Namespace, Owner};
use crate::lean::*;
use rusqlite::{OptionalExtension, params};

pub(in crate::lean) fn session_branch_identity(conversation: &str) -> String {
    format!("branch:{conversation}")
}

impl Store {
    pub(in crate::lean) fn runtime_name_of(
        &self,
        namespace: Namespace,
        identity: &str,
    ) -> Result<Option<Owner>> {
        Ok(self
            .db()
            .query_row(
                "SELECT name,target,legacy FROM runtime_names
                 WHERE namespace=?1 AND identity=?2",
                params![namespace.as_str(), identity],
                |row| {
                    Ok(Owner {
                        namespace,
                        identity: identity.to_owned(),
                        name: row.get(0)?,
                        target: row.get(1)?,
                        legacy: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub(in crate::lean) fn plan_runtime_rename(
        &self,
        namespace: Namespace,
        identity: &str,
        name: &str,
        target: &str,
    ) -> Result<()> {
        self.db().execute(
            "INSERT INTO runtime_names(namespace,identity,name,target) VALUES(?1,?2,?3,?4)
             ON CONFLICT(namespace,identity) DO UPDATE SET target=?4",
            params![namespace.as_str(), identity, name, target],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn renamed_session_branch(
        &self,
        conversation: &str,
    ) -> Result<Option<(String, String)>> {
        Ok(self
            .runtime_name_of(Namespace::Session, &session_branch_identity(conversation))?
            .and_then(|row| Some((row.legacy?, row.name))))
    }

    pub(in crate::lean) fn current_session_branch(
        &self,
        conversation: &str,
        branch: &str,
    ) -> Result<String> {
        Ok(match self.renamed_session_branch(conversation)? {
            Some((former, current)) if former == branch => current,
            _ => branch.to_owned(),
        })
    }
}
