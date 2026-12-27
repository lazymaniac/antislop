use super::*;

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

pub(super) fn rewrite_column(
    tx: &Transaction<'_>,
    table: &str,
    column: &str,
    former: &Path,
    current: &Path,
) -> Result<()> {
    let rows = {
        let mut statement = tx.prepare(&format!(
            "SELECT rowid,{column} FROM {table} WHERE instr({column},?1)>0"
        ))?;
        statement
            .query_map([utf8(former)?], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for (row, value) in rows {
        if let Some(value) = moved(&value, former, current)? {
            tx.execute(
                &format!("UPDATE {table} SET {column}=?2 WHERE rowid=?1"),
                params![row, value],
            )?;
        }
    }
    Ok(())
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
    for context in contexts_naming(tx, former)? {
        rewrite_context(tx, context, former, current)?;
    }
    Ok(())
}

fn contexts_naming(tx: &Transaction<'_>, former: &Path) -> Result<Vec<StoredContext>> {
    let mut statement = tx.prepare(
        "SELECT turn_id,cwd,add_dirs,provider_session_id FROM run_contexts
         WHERE instr(cwd,?1)>0 OR instr(provider_session_id,?1)>0
         OR EXISTS(SELECT 1 FROM json_each(add_dirs) WHERE instr(value,?1)>0)",
    )?;
    let rows = statement.query_map([utf8(former)?], |row| {
        Ok(StoredContext {
            turn: row.get(0)?,
            cwd: row.get(1)?,
            add_dirs: row.get(2)?,
            session: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn rewrite_context(
    tx: &Transaction<'_>,
    context: StoredContext,
    former: &Path,
    current: &Path,
) -> Result<()> {
    let cwd = moved(&context.cwd, former, current)?;
    let add_dirs = moved_directories(&context.add_dirs, former, current)?;
    let session = match &context.session {
        Some(session) => moved(session, former, current)?,
        None => None,
    };
    if cwd.is_none() && add_dirs.is_none() && session.is_none() {
        return Ok(());
    }
    tx.execute(
        "UPDATE run_contexts SET cwd=?2,add_dirs=?3,provider_session_id=?4 WHERE turn_id=?1",
        params![
            context.turn,
            cwd.as_ref().unwrap_or(&context.cwd),
            add_dirs.unwrap_or(context.add_dirs),
            session.or(context.session)
        ],
    )?;
    mark_moved(tx, &context.turn, &context.cwd)
}

fn moved_directories(encoded: &str, former: &Path, current: &Path) -> Result<Option<String>> {
    let mut directories: Vec<String> = serde_json::from_str(encoded)?;
    let mut any_moved = false;
    for directory in &mut directories {
        if let Some(path) = moved(directory, former, current)? {
            *directory = path;
            any_moved = true;
        }
    }
    Ok(any_moved
        .then(|| serde_json::to_string(&directories))
        .transpose()?)
}

struct StoredSession {
    turn: String,
    session: String,
    cwd: Option<String>,
}

fn rewrite_turn_sessions(tx: &Transaction<'_>, former: &Path, current: &Path) -> Result<()> {
    for row in sessions_naming(tx, former)? {
        let Some(session) = moved(&row.session, former, current)? else {
            continue;
        };
        tx.execute(
            "UPDATE turns SET session_id=?2 WHERE id=?1",
            params![row.turn, session],
        )?;
        mark_moved(tx, &row.turn, row.cwd.as_deref().unwrap_or(utf8(former)?))?;
    }
    Ok(())
}

fn sessions_naming(tx: &Transaction<'_>, former: &Path) -> Result<Vec<StoredSession>> {
    let mut statement = tx.prepare(
        "SELECT t.id,t.session_id,r.cwd FROM turns t
         LEFT JOIN run_contexts r ON r.turn_id=t.id WHERE instr(t.session_id,?1)>0",
    )?;
    let rows = statement.query_map([utf8(former)?], |row| {
        Ok(StoredSession {
            turn: row.get(0)?,
            session: row.get(1)?,
            cwd: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}
