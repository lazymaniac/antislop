use super::runtime_names::Namespace;
use super::*;
use crate::lean::paths::relocate;
use crate::require;
use rusqlite::Transaction;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub(in crate::lean) struct PendingName {
    pub namespace: Namespace,
    pub identity: String,
    pub name: String,
    pub target: String,
}

pub(in crate::lean) struct RuntimeMove<'a> {
    pub pending: &'a PendingName,
    pub former_and_current_paths: &'a [(PathBuf, PathBuf)],
    pub former_and_current_branch: Option<(&'a str, &'a str)>,
    pub repository: Option<&'a str>,
}

impl Store {
    pub(in crate::lean) fn pending_runtime_names(&self) -> Result<Vec<PendingName>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT namespace,identity,name,target FROM runtime_names
             WHERE target IS NOT NULL AND namespace IN ('checkout','plan')
             ORDER BY detail IS NOT NULL, rowid",
        )?;
        let rows = statement.query_map([], |row| {
            let namespace = if row.get::<_, String>(0)? == Namespace::Plan.as_str() {
                Namespace::Plan
            } else {
                Namespace::Checkout
            };
            Ok(PendingName {
                namespace,
                identity: row.get(1)?,
                name: row.get(2)?,
                target: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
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
        let renamed = tx.execute(
            "UPDATE runtime_names SET name=target,legacy=name,target=NULL,detail=NULL
             WHERE namespace=?1 AND identity=?2 AND target=?3",
            params![
                record.pending.namespace.as_str(),
                record.pending.identity,
                record.pending.target
            ],
        )?;
        require(
            renamed == 1,
            "the registry row changed during its migration",
        )?;
        for (former, current) in record.former_and_current_paths {
            rewrite_stored_paths(&tx, former, current)?;
            tx.execute(
                "INSERT OR REPLACE INTO runtime_moves(former,current,repository,done)
                 VALUES(?1,?2,?3,1)",
                params![utf8(former)?, utf8(current)?, record.repository],
            )?;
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

    pub(in crate::lean) fn former_paths(&self, current: &Path) -> Result<Vec<PathBuf>> {
        let db = self.db();
        let mut statement =
            db.prepare("SELECT former FROM runtime_moves WHERE current=?1 ORDER BY former")?;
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

    pub(in crate::lean) fn recorded_projects(&self) -> Result<BTreeMap<String, String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT project,identity FROM project_identities")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn conversation_projects(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT DISTINCT project FROM conversations")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn plan_spec_ids(&self) -> Result<Vec<(String, String)>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT plan_id,json_extract(spec,'$.id') FROM tasks
             WHERE CASE WHEN json_valid(spec) THEN json_type(spec,'$.id') END='text'",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn plan_ids(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT id FROM plans")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn run_directories(&self) -> Result<Vec<(String, PathBuf)>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT DISTINCT c.project,r.cwd FROM run_contexts r
             JOIN turns t ON t.id=r.turn_id JOIN conversations c ON c.id=t.conversation_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::Invalid(format!("path is not UTF-8: {}", path.display())))
}

pub(in crate::lean) fn rewrite_stored_paths(
    tx: &Transaction<'_>,
    former: &Path,
    current: &Path,
) -> Result<()> {
    rewrite_run_contexts(tx, former, current)?;
    rewrite_turn_sessions(tx, former, current)
}

fn moved(value: &str, former: &Path, current: &Path) -> Result<Option<String>> {
    relocate(Path::new(value), former, current)
        .map(|path| Ok(utf8(&path)?.to_owned()))
        .transpose()
}

fn mark_moved(tx: &Transaction<'_>, turn: &str, former_cwd: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO moved_contexts(turn_id,former_cwd) VALUES(?1,?2)",
        params![turn, former_cwd],
    )?;
    Ok(())
}

struct StoredContext {
    turn: String,
    cwd: String,
    add_dirs: String,
    session: Option<String>,
}

fn rewrite_run_contexts(tx: &Transaction<'_>, former: &Path, current: &Path) -> Result<()> {
    let rows = {
        let mut statement = tx.prepare(
            "SELECT turn_id,cwd,add_dirs,provider_session_id FROM run_contexts
             WHERE instr(cwd,?1)>0 OR instr(provider_session_id,?1)>0
             OR EXISTS(SELECT 1 FROM json_each(add_dirs) WHERE instr(value,?1)>0)",
        )?;
        statement
            .query_map([utf8(former)?], |row| {
                Ok(StoredContext {
                    turn: row.get(0)?,
                    cwd: row.get(1)?,
                    add_dirs: row.get(2)?,
                    session: row.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for row in rows {
        let cwd = moved(&row.cwd, former, current)?;
        let mut add_dirs: Vec<String> = serde_json::from_str(&row.add_dirs)?;
        let mut dirs_moved = false;
        for directory in &mut add_dirs {
            if let Some(path) = moved(directory, former, current)? {
                *directory = path;
                dirs_moved = true;
            }
        }
        let session = match &row.session {
            Some(session) => moved(session, former, current)?,
            None => None,
        };
        if cwd.is_none() && !dirs_moved && session.is_none() {
            continue;
        }
        tx.execute(
            "UPDATE run_contexts SET cwd=?2,add_dirs=?3,provider_session_id=?4 WHERE turn_id=?1",
            params![
                row.turn,
                cwd.as_ref().unwrap_or(&row.cwd),
                serde_json::to_string(&add_dirs)?,
                session.or(row.session)
            ],
        )?;
        mark_moved(tx, &row.turn, &row.cwd)?;
    }
    Ok(())
}

fn rewrite_turn_sessions(tx: &Transaction<'_>, former: &Path, current: &Path) -> Result<()> {
    let rows = {
        let mut statement = tx.prepare(
            "SELECT t.id,t.session_id,r.cwd FROM turns t
             LEFT JOIN run_contexts r ON r.turn_id=t.id WHERE instr(t.session_id,?1)>0",
        )?;
        statement
            .query_map([utf8(former)?], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for (turn, session, cwd) in rows {
        let Some(session) = moved(&session, former, current)? else {
            continue;
        };
        tx.execute(
            "UPDATE turns SET session_id=?2 WHERE id=?1",
            params![turn, session],
        )?;
        mark_moved(tx, &turn, cwd.as_deref().unwrap_or(utf8(former)?))?;
    }
    Ok(())
}
