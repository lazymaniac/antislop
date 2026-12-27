use super::runtime_names::{Namespace, Owner};
use super::*;
use crate::lean::paths::{project_identity, relocate};
use crate::require;
use rusqlite::Transaction;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[path = "runtime_moves/listing.rs"]
mod listing;
#[path = "runtime_moves/rewrite.rs"]
mod rewrite;
use rewrite::rewrite_column;
pub(in crate::lean) use rewrite::rewrite_stored_paths;

#[derive(Clone, Debug)]
pub(in crate::lean) struct PendingName {
    pub namespace: Namespace,
    pub identity: String,
    pub name: String,
    pub target: String,
}

impl PendingName {
    pub(in crate::lean) fn of(owner: &Owner) -> Option<Self> {
        Some(Self {
            namespace: owner.namespace,
            identity: owner.identity.clone(),
            name: owner.name.clone(),
            target: owner.target.clone()?,
        })
    }
}

pub(in crate::lean) struct RuntimeMove<'a> {
    pub renames: &'a [PendingName],
    pub former_and_current_paths: &'a [(PathBuf, PathBuf)],
    pub former_and_current_branch: Option<(&'a str, &'a str)>,
    pub repository: Option<&'a str>,
}

#[derive(Debug)]
pub(in crate::lean) struct PendingRepair {
    pub former: PathBuf,
    pub current: PathBuf,
}

pub(in crate::lean) struct Relocation<'a> {
    pub former: &'a Path,
    pub current: &'a Path,
    pub repairs: &'a [PathBuf],
    pub moved: &'a [PathBuf],
}

impl Store {
    pub(in crate::lean) fn record_relocation(&self, record: &Relocation<'_>) -> Result<()> {
        let Relocation {
            former,
            current,
            repairs,
            moved: directories,
        } = record;
        let mut db = self.db();
        let tx = db.transaction()?;
        rewrite_stored_paths(&tx, former, current)?;
        rewrite_column(&tx, "runtime_activations", "log", former, current)?;
        rewrite_column(&tx, "runtime_moves", "current", former, current)?;
        rewrite_column(&tx, "verification_checks", "log", former, current)?;
        for column in ["claimed_session", "completed_session"] {
            rewrite_column(&tx, "interview_reframings", column, former, current)?;
        }
        let was = |path: &Path| {
            relocate(path, current, former)
                .ok_or_else(|| Error::Invalid(format!("{} did not move", path.display())))
        };
        for path in *directories {
            tx.execute(
                "INSERT OR IGNORE INTO runtime_moves(former,current,done) VALUES(?1,?2,1)",
                params![utf8(&was(path)?)?, utf8(path)?],
            )?;
        }
        for path in *repairs {
            tx.execute(
                "INSERT OR REPLACE INTO runtime_moves(former,current,done) VALUES(?1,?2,0)",
                params![utf8(&was(path)?)?, utf8(path)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn repair_pending(&self, path: &Path) -> bool {
        let Ok(path) = utf8(path) else {
            return false;
        };
        self.db()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runtime_moves
                 WHERE done=0 AND (former=?1 OR current=?1))",
                [path],
                |row| row.get(0),
            )
            .unwrap_or(true)
    }

    pub(in crate::lean) fn require_repaired(&self, kind: &str, checkout: &Path) -> Result<()> {
        require(
            !self.repair_pending(checkout),
            &format!(
                "the {kind} {path} still waits for its Git link to be repaired and was not \
                 touched: restore its repository or fix the cause reported for it, or remove \
                 {path} if the uncommitted work in it is not needed, then restart antislop",
                path = checkout.display()
            ),
        )
    }

    pub(in crate::lean) fn set_repair_repository(
        &self,
        repair: &PendingRepair,
        repository: &str,
    ) -> Result<()> {
        self.db().execute(
            "UPDATE runtime_moves SET repository=?2 WHERE former=?1",
            params![utf8(&repair.former)?, repository],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn finish_repair(&self, repair: &PendingRepair) -> Result<()> {
        self.db().execute(
            "UPDATE runtime_moves SET done=1 WHERE former=?1",
            [utf8(&repair.former)?],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn forget_repair(&self, repair: &PendingRepair) -> Result<()> {
        self.db().execute(
            "DELETE FROM runtime_moves WHERE former=?1 AND done=0",
            [utf8(&repair.former)?],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn block_prune(&self) {
        self.prune_blocked.store(true, Ordering::SeqCst);
    }

    pub(in crate::lean) fn may_prune(&self, project: &Path) -> bool {
        if self.prune_blocked.load(Ordering::SeqCst) {
            return false;
        }
        let repositories = self
            .db()
            .prepare("SELECT DISTINCT repository FROM runtime_moves WHERE done=0")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, Option<String>>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()
            });
        let repositories = match repositories {
            Ok(repositories) => repositories,
            Err(error) => {
                eprintln!("antislop: pruning is stopped, pending repairs are unreadable: {error}");
                self.block_prune();
                return false;
            }
        };
        if repositories.is_empty() {
            return true;
        }
        project_identity(project).is_ok_and(|identity| {
            repositories
                .iter()
                .all(|pending| pending.as_ref().is_some_and(|pending| *pending != identity))
        })
    }

    pub(in crate::lean) fn set_runtime_name_detail(
        &self,
        pending: &PendingName,
        detail: &str,
    ) -> Result<()> {
        self.db().execute(
            "UPDATE runtime_names SET detail=?3 WHERE namespace=?1 AND identity=?2",
            params![pending.namespace.as_str(), pending.identity, detail],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn commit_runtime_move(&self, record: &RuntimeMove<'_>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for pending in record.renames {
            let renamed = tx.execute(
                "UPDATE runtime_names SET name=target,legacy=name,target=NULL,detail=NULL
                 WHERE namespace=?1 AND identity=?2 AND target=?3",
                params![pending.namespace.as_str(), pending.identity, pending.target],
            )?;
            require(
                renamed == 1,
                "the registry row changed during its migration",
            )?;
        }
        for (former, current) in record.former_and_current_paths {
            record_move(&tx, former, current, record.repository)?;
        }
        if let Some((former, current)) = record.former_and_current_branch {
            tx.execute(
                "UPDATE tasks SET feedback=json_set(feedback,'$.integration.branch',?2)
                 WHERE CASE WHEN json_valid(feedback)
                       THEN json_extract(feedback,'$.integration.branch') END=?1",
                params![former, current],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn turn_moved_from(&self, turn: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT former_cwd FROM moved_contexts WHERE turn_id=?1",
                [turn],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Where `turn` worked before, if its working directory moved. A row
    /// alone does not say so: a moved session file or added directory writes
    /// one too, with the unchanged working directory as the former one.
    pub(in crate::lean) fn cwd_moved_from(
        &self,
        turn: &str,
        current: &Path,
    ) -> Result<Option<PathBuf>> {
        let former = self.turn_moved_from(turn)?.map(PathBuf::from);
        Ok(former.filter(|former| former != current))
    }

    pub(in crate::lean) fn former_paths(&self, current: &Path) -> Result<Vec<PathBuf>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT former FROM runtime_moves WHERE current=?1 ORDER BY rowid")?;
        let rows = statement.query_map([utf8(current)?], |row| row.get::<_, String>(0))?;
        Ok(rows
            .map(|row| row.map(PathBuf::from))
            .collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn runtime_conversation(
        &self,
        plan: Option<&str>,
        task: Option<&str>,
    ) -> Result<Option<String>> {
        let (query, id) = match (plan, task) {
            (Some(plan), _) => ("SELECT conversation_id FROM plans WHERE id=?1", plan),
            (None, Some(task)) => ("SELECT conversation_id FROM tasks WHERE id=?1", task),
            (None, None) => return Ok(None),
        };
        Ok(self
            .db()
            .query_row(query, [id], |row| row.get(0))
            .optional()?)
    }
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::Invalid(format!("path is not UTF-8: {}", path.display())))
}

fn record_move(
    tx: &Transaction<'_>,
    former: &Path,
    current: &Path,
    repository: Option<&str>,
) -> Result<()> {
    rewrite_stored_paths(tx, former, current)?;
    rewrite_column(tx, "runtime_moves", "current", former, current)?;
    tx.execute(
        "INSERT OR REPLACE INTO runtime_moves(former,current,repository,done)
         VALUES(?1,?2,?3,1)",
        params![utf8(former)?, utf8(current)?, repository],
    )?;
    Ok(())
}
