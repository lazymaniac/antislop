//! Project-local input history, and where the user left each session. Each
//! submission adds one small SQLite row; concurrent frontends append
//! independently instead of overwriting a snapshot.

use crate::Result;
use rusqlite::{Connection, params};
use std::path::Path;

pub const LIMIT: usize = 1000;

fn open(path: &Path) -> Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_millis(100))?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS input_history(
             id INTEGER PRIMARY KEY, text TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS last_seen(
             conversation TEXT PRIMARY KEY, seq INTEGER NOT NULL, at_ms INTEGER NOT NULL);",
    )?;
    Ok(connection)
}

pub fn load(path: &Path) -> Result<Vec<String>> {
    let connection = open(path)?;
    let mut statement = connection.prepare(
        "SELECT text FROM (SELECT id,text FROM input_history ORDER BY id DESC LIMIT ?1)
         ORDER BY id",
    )?;
    let rows = statement.query_map([LIMIT as i64], |row| row.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn append(path: &Path, text: &str) -> Result<()> {
    let mut connection = open(path)?;
    let transaction = connection.transaction()?;
    transaction.execute("INSERT INTO input_history(text) VALUES(?1)", params![text])?;
    transaction.execute(
        "DELETE FROM input_history WHERE id <= (
             SELECT id FROM input_history ORDER BY id DESC LIMIT 1 OFFSET ?1)",
        [LIMIT as i64],
    )?;
    transaction.commit()?;
    Ok(())
}

/// The last event of a session that was there while its user was, and when
/// they last did something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub seq: u64,
    pub at_ms: i64,
}

pub fn load_seen(path: &Path) -> Result<Vec<(String, Seen)>> {
    let connection = open(path)?;
    let mut statement = connection.prepare("SELECT conversation,seq,at_ms FROM last_seen")?;
    let rows = statement.query_map([], |row| {
        let seen = Seen {
            seq: row.get::<_, i64>(1)? as u64,
            at_ms: row.get(2)?,
        };
        Ok((row.get(0)?, seen))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Another window may have been used later: the latest stands.
pub fn save_seen(path: &Path, conversation: &str, seen: Seen) -> Result<()> {
    open(path)?.execute(
        "INSERT INTO last_seen(conversation,seq,at_ms) VALUES(?1,?2,?3)
         ON CONFLICT(conversation) DO UPDATE SET seq=excluded.seq, at_ms=excluded.at_ms
         WHERE excluded.at_ms > last_seen.at_ms",
        params![conversation, seen.seq as i64, seen.at_ms],
    )?;
    Ok(())
}

pub fn forget_seen(path: &Path, conversation: &str) -> Result<()> {
    open(path)?.execute(
        "DELETE FROM last_seen WHERE conversation=?1",
        [conversation],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::store::QueryExt;

    #[test]
    fn a_session_is_left_where_it_was_seen_last() {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join("history.db");
        assert!(load_seen(&path).unwrap().is_empty());
        let seen = |seq, at_ms| Seen { seq, at_ms };
        save_seen(&path, "a", seen(5, 100)).unwrap();
        save_seen(&path, "b", seen(1, 50)).unwrap();
        save_seen(&path, "a", seen(9, 200)).unwrap();
        // A window that stood idle since then writes last.
        save_seen(&path, "a", seen(7, 150)).unwrap();
        let mut known = load_seen(&path).unwrap();
        known.sort_by(|(a, _), (b, _)| a.cmp(b));
        let wanted = [
            ("a".to_owned(), seen(9, 200)),
            ("b".to_owned(), seen(1, 50)),
        ];
        assert_eq!(known, wanted);
        forget_seen(&path, "a").unwrap();
        assert_eq!(load_seen(&path).unwrap(), wanted[1..]);
    }

    #[test]
    fn only_the_latest_thousand_submissions_are_kept_in_order() {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join("history.db");
        for index in 0..LIMIT + 2 {
            append(&path, &format!("message {index}")).unwrap();
        }
        let entries = load(&path).unwrap();
        assert_eq!(entries.len(), LIMIT);
        assert_eq!(entries.first().unwrap(), "message 2");
        assert_eq!(entries.last().unwrap(), &format!("message {}", LIMIT + 1));
        let connection = open(&path).unwrap();
        let count: i64 = connection
            .query_value("SELECT COUNT(*) FROM input_history", [])
            .unwrap();
        assert_eq!(count, LIMIT as i64);
    }
}
